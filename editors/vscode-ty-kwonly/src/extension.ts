// VS Code client for the `ty-kwonly` language server.
//
// `ty-kwonly` is a build of ty that only reports the `keyword-only-function` rule. This extension
// starts `ty-kwonly server` for Python files, and adds commands that apply the rule's fixes to the
// whole workspace with `ty-kwonly check --fix`.
//
// The extension uses its own settings section (`tyKwonly`), output channel, and diagnostic source
// (`ty-kwonly`), so it can run next to the ty and Ruff extensions without sharing their settings
// or code actions.

import * as vscode from "vscode";
import {
  LanguageClient,
  LanguageClientOptions,
  ServerOptions,
  TransportKind,
} from "vscode-languageclient/node";

const SECTION = "tyKwonly";
const NAME = "ty-kwonly";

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
    initializationOptions: {
      logLevel: settings.get<string | null>("logLevel") ?? undefined,
      logFile: settings.get<string | null>("logFile") ?? undefined,
      untrustedWorkspace: !vscode.workspace.isTrusted,
    },
    synchronize: {
      configurationSection: SECTION,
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
  const flags = unsafe ? "--fix --unsafe-fixes" : "--fix";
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
