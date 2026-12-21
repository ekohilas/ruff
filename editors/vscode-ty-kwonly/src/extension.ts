// VS Code client for the `ty-kwonly` language server.
//
// `ty-kwonly` is a build of ty that only reports the `keyword-only-function` rule. This extension
// starts `ty-kwonly server` for Python files, and adds commands that apply the rule's fixes to the
// whole workspace with `ty-kwonly check --fix`.
//
// The extension uses its own settings section (`tyKwonly`), output channel, and diagnostic source
// (`ty-kwonly`), so it can run next to the ty and Ruff extensions without sharing their settings
// or code actions.
//
// `ty-kwonly` is otherwise a complete ty, so the extension configures it to only do what ty and
// Ruff don't: report `keyword-only-function` diagnostics and offer their code actions. Every
// other rule, syntax errors, and language services such as hover and completions are turned off
// through ty's own settings.

import * as vscode from "vscode";
import {
  LanguageClient,
  LanguageClientOptions,
  ServerOptions,
  TransportKind,
} from "vscode-languageclient/node";

const SECTION = "tyKwonly";
const NAME = "ty-kwonly";

/// The rules that ty-kwonly reports. Later entries take precedence over earlier ones, so
/// `keyword-only-function` stays enabled after `all` turns every rule off, and rules from the
/// `tyKwonly.configuration` setting, which come after these, can change its severity.
const RULES: Record<string, string> = { all: "ignore", "keyword-only-function": "warn" };

/// The same rules as a `--config` option for `ty-kwonly check`.
const RULES_CONFIG_OPTION = 'rules = { all = "ignore", keyword-only-function = "warn" }';

/// Restricts the settings that the server reads to what ty-kwonly adds next to ty and Ruff.
///
/// `settings` is the `tyKwonly` settings section, in the shape of ty's client options.
function restrictSettings(settings: unknown): Record<string, unknown> {
  const options = isRecord(settings) ? settings : {};
  const configuration = isRecord(options.configuration) ? options.configuration : {};
  const rules = isRecord(configuration.rules) ? configuration.rules : {};
  return {
    ...options,
    configuration: { ...configuration, rules: { ...RULES, ...rules } },
    // ty and Ruff already report syntax errors and provide hover, completions, and the other
    // language services.
    showSyntaxErrors: false,
    disableLanguageServices: true,
  };
}

/// Returns `true` for `keyword-only-function` diagnostics.
///
/// The settings above turn off everything else that can be configured. The server also reports a
/// few diagnostics that no setting controls, such as `reveal_type` output and hints for unused
/// variables. ty's own server reports them too, so the extension drops them.
function isKeywordOnlyDiagnostic(diagnostic: vscode.Diagnostic): boolean {
  const code = typeof diagnostic.code === "object" ? diagnostic.code.value : diagnostic.code;
  return code === "keyword-only-function";
}

/// Keeps only the `keyword-only-function` diagnostics of a full pull diagnostic report.
function filterReport<T extends { kind: string }>(report: T): T {
  if (report.kind !== "full" || !("items" in report) || !Array.isArray(report.items)) {
    return report;
  }
  return { ...report, items: report.items.filter(isKeywordOnlyDiagnostic) };
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

let client: LanguageClient | undefined;
let outputChannel: vscode.LogOutputChannel | undefined;

export async function activate(context: vscode.ExtensionContext): Promise<void> {
  outputChannel = vscode.window.createOutputChannel(NAME, { log: true });
  context.subscriptions.push(outputChannel, { dispose: () => void stop() });

  context.subscriptions.push(
    vscode.commands.registerCommand(`${SECTION}.restart`, () => restart()),
    vscode.commands.registerCommand(`${SECTION}.fixCalls`, () => runFix({ unsafe: false })),
    vscode.commands.registerCommand(`${SECTION}.fixAll`, () => runFix({ unsafe: true })),
    vscode.workspace.onDidChangeConfiguration(async (event) => {
      // The server reads the other settings through `workspace/configuration`; these ones
      // change how the server process is started.
      if (
        event.affectsConfiguration(`${SECTION}.enable`) ||
        event.affectsConfiguration(`${SECTION}.path`) ||
        event.affectsConfiguration(`${SECTION}.logLevel`) ||
        event.affectsConfiguration(`${SECTION}.logFile`)
      ) {
        await restart();
      }
    }),
    vscode.workspace.onDidGrantWorkspaceTrust(() => restart()),
  );

  await start();
}

export async function deactivate(): Promise<void> {
  await stop();
}

/// Returns the command that runs `ty-kwonly`.
function executable(): string {
  const configured = vscode.workspace.getConfiguration(SECTION).get<string>("path");
  return configured && configured.trim() !== "" ? configured : NAME;
}

async function start(): Promise<void> {
  const settings = vscode.workspace.getConfiguration(SECTION);
  if (!settings.get<boolean>("enable", true)) {
    outputChannel?.info(`${NAME} is disabled by the \`${SECTION}.enable\` setting.`);
    return;
  }

  const command = executable();
  const serverOptions: ServerOptions = {
    command,
    args: ["server"],
    transport: TransportKind.stdio,
  };

  const clientOptions: LanguageClientOptions = {
    documentSelector: [
      { scheme: "file", language: "python" },
      { scheme: "untitled", language: "python" },
      { scheme: "vscode-notebook-cell", language: "python" },
    ],
    outputChannel,
    traceOutputChannel: outputChannel,
    // Clients that can't answer `workspace/configuration` requests send these options instead.
    initializationOptions: {
      ...restrictSettings(JSON.parse(JSON.stringify(settings))),
      logLevel: settings.get<string | null>("logLevel") ?? undefined,
      logFile: settings.get<string | null>("logFile") ?? undefined,
      untrustedWorkspace: !vscode.workspace.isTrusted,
    },
    synchronize: {
      configurationSection: SECTION,
    },
    middleware: {
      handleDiagnostics: (uri, diagnostics, next) =>
        next(uri, diagnostics.filter(isKeywordOnlyDiagnostic)),
      provideDiagnostics: async (document, previousResultId, token, next) => {
        const report = await next(document, previousResultId, token);
        return report ? filterReport(report) : report;
      },
      provideWorkspaceDiagnostics: async (resultIds, token, resultReporter, next) => {
        const report = await next(resultIds, token, (chunk) =>
          resultReporter(chunk ? { items: chunk.items.map(filterReport) } : chunk),
        );
        return report ? { items: report.items.map(filterReport) } : report;
      },
      workspace: {
        // The server requests the `tyKwonly` section for each workspace folder.
        configuration: async (params, token, next) => {
          const result = await next(params, token);
          if (!Array.isArray(result)) {
            return result;
          }
          return result.map((value, index) =>
            params.items[index]?.section === SECTION ? restrictSettings(value) : value,
          );
        },
      },
    },
  };

  client = new LanguageClient(SECTION, NAME, serverOptions, clientOptions);
  outputChannel?.info(`Starting \`${command} server\``);
  try {
    await client.start();
  } catch (error) {
    client = undefined;
    const message =
      `Failed to start \`${command} server\`. Install ty-kwonly, or set \`${SECTION}.path\` ` +
      `to the executable. ${String(error)}`;
    outputChannel?.error(message);
    void vscode.window.showErrorMessage(message);
  }
}

async function stop(): Promise<void> {
  const running = client;
  client = undefined;
  if (running) {
    await running.stop();
  }
}

async function restart(): Promise<void> {
  await stop();
  await start();
}

/// Runs `ty-kwonly check --fix` in a terminal for every workspace folder.
///
/// The safe fixes only rewrite calls to pass arguments by keyword. The unsafe fixes also make the
/// definitions keyword-only, which breaks callers that ty can't resolve, so the command asks for
/// confirmation first.
async function runFix({ unsafe }: { unsafe: boolean }): Promise<void> {
  const folders = vscode.workspace.workspaceFolders ?? [];
  if (folders.length === 0) {
    void vscode.window.showWarningMessage(`${NAME}: open a folder to fix it.`);
    return;
  }

  if (unsafe) {
    const answer = await vscode.window.showWarningMessage(
      "Make every function in the workspace keyword-only and update the calls that ty can resolve? " +
        "Callers that ty can't resolve, such as code outside the workspace, will break.",
      { modal: true },
      "Apply fixes",
    );
    if (answer !== "Apply fixes") {
      return;
    }
  }

  // Unsaved changes would conflict with the files that the command rewrites.
  await vscode.workspace.saveAll(false);

  const command = executable();
  // Without the rule selection, `--fix` would also apply the fixes of ty's other rules.
  const flags = `--config ${shellQuote(RULES_CONFIG_OPTION)} ${unsafe ? "--fix --unsafe-fixes" : "--fix"}`;
  const terminal = vscode.window.createTerminal({ name: NAME });
  terminal.show();
  for (const folder of folders) {
    terminal.sendText(
      `${shellQuote(command)} check ${flags} --project ${shellQuote(folder.uri.fsPath)}`,
    );
  }
}

function shellQuote(value: string): string {
  if (/^[\w@%+=:,./-]+$/.test(value)) {
    return value;
  }
  if (process.platform === "win32") {
    return `"${value.replace(/"/g, '""')}"`;
  }
  return `'${value.replace(/'/g, "'\\''")}'`;
}
