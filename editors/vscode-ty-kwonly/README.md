# ty-kwonly for VS Code

Reports Python functions that accept positional arguments, and calls that pass them, and fixes both
across files:

```python
def f(a, b, c): ...       # warning: `f` accepts positional arguments
f("a", "b", "c")          # warning: call passes `a`, `b`, and `c` positionally

def f(*, a, b, c): ...    # after the fix
f(a="a", b="b", c="c")
```

The diagnostics come from `ty-kwonly`, a build of the [ty](https://github.com/astral-sh/ty) type
checker with the `keyword-only-function` rule. ty resolves each call to the function it invokes, so
calls are found in other modules, through methods and constructors, and through imports.

The extension runs next to the ty and Ruff extensions without interfering with them: it starts its
own server process (`ty-kwonly server`), reads its own settings (`tyKwonly.*`), and labels its
diagnostics `ty-kwonly`. It also configures the server to report nothing but
`keyword-only-function`: every other rule is turned off, even when the project's configuration
enables it, and so are syntax errors and ty's language services such as hover and completions.

## Requirements

Build and install `ty-kwonly` from the repository root:

```bash
cargo install --path crates/ty --bin ty-kwonly
```

Or build it and point `tyKwonly.path` at the executable:

```bash
cargo build --release --bin ty-kwonly
```

## Fixes

On a function definition, the quick fixes are:

- **Make the parameters keyword-only and update all calls**: inserts the `*` separator and rewrites
    every call that ty finds in the project, in all files.
- **Make the parameters keyword-only**: only changes the definition.

On a call, **Pass the arguments by keyword** rewrites the positional arguments.

To fix the whole workspace at once, run one of these commands from the command palette:

- **ty-kwonly: Pass arguments by keyword in all calls (safe fixes)** runs `ty-kwonly check --fix`.
    These fixes keep the program's behavior: they rewrite calls, remove `/` markers when that can't
    change a call, and make nested functions keyword-only when ty sees every call to them.
- **ty-kwonly: Make all functions keyword-only and update their calls (unsafe fixes)** runs
    `ty-kwonly check --fix --unsafe-fixes`. Callers that ty can't resolve, such as code outside the
    project or functions stored in containers, break when the definitions change, so review the
    result.

Both commands pass `--config 'rules = { all = "ignore", keyword-only-function = "warn" }'`, so that
they don't apply the fixes of ty's other rules.

## Settings

| Setting                      | Default         | Description                                                             |
| ---------------------------- | --------------- | ----------------------------------------------------------------------- |
| `tyKwonly.enable`            | `true`          | Run the language server.                                                |
| `tyKwonly.path`              | `""`            | Path to `ty-kwonly`. When empty, uses `ty-kwonly` from the `PATH`.      |
| `tyKwonly.diagnosticMode`    | `openFilesOnly` | `openFilesOnly` or `workspace`.                                         |
| `tyKwonly.configuration`     | `null`          | Inline configuration with the `ty.toml` schema.                         |
| `tyKwonly.configurationFile` | `null`          | Path to a `ty.toml` file to use instead of the project's configuration. |
| `tyKwonly.logLevel`          | `null`          | Log level of the server.                                                |
| `tyKwonly.logFile`           | `null`          | Path to a log file. Defaults to the `ty-kwonly` output channel.         |

To report the rule as an error instead of a warning:

```json
{
  "tyKwonly.configuration": {
    "rules": { "keyword-only-function": "error" }
  }
}
```

To silence one diagnostic, add `# ty: ignore[keyword-only-function]` to the line.

## Development

```bash
npm install
npm run compile
npm run package   # creates ty-kwonly-<version>.vsix
```

Install the `.vsix` with **Extensions: Install from VSIX...**.
