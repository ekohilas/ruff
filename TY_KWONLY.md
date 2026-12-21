# ty-kwonly

`ty-kwonly` is a fork of the ty type checker that reports a single rule, `keyword-only-function`.
The rule reports Python functions whose parameters can be passed positionally, and the calls that
pass them, and fixes both:

```python
def f(a, b, c): ...       # warning[keyword-only-function]
f("a", "b", "c")          # warning[keyword-only-function]

def f(*, a, b, c): ...    # after `ty-kwonly check --fix --unsafe-fixes`
f(a="a", b="b", c="c")
```

A syntactic linter such as Ruff can't implement this rule: to rewrite a call, it has to know which
function the call invokes and which parameter each positional argument binds to, and the function
is often defined in another module or reached through a method, a constructor, or an import. ty
already resolves calls this way, so the rule lives in ty's semantic crate
(`crates/ty_python_semantic/src/types/keyword_only.rs`), and this fork exists until ty supports
rules like it.

The rule's documentation, including what it ignores and when its fixes are unsafe, is in
[`crates/ty_python_semantic/resources/lint_docs/keyword-only-function.md`](crates/ty_python_semantic/resources/lint_docs/keyword-only-function.md).

## Running it next to ty and Ruff

The fork is meant to run alongside unmodified ty and Ruff installations:

- The executable is called `ty-kwonly`, not `ty`.
- The language server reports itself as `ty-kwonly`, labels its diagnostics `ty-kwonly`, reads its
    editor settings from the `tyKwonly` section, and registers `tyKwonly.*` commands, so its
    diagnostics, code actions, and settings don't mix with ty's.

The fork still reads ty's configuration files (`ty.toml` and `[tool.ty]` in `pyproject.toml`) for
the Python environment and the files to check. Use `# ty: ignore[keyword-only-function]` to
suppress a diagnostic. ty itself reports that comment as an unknown rule unless
`unknown-rule-in-ignore-comment` is ignored in its configuration.

## Command line

```bash
cargo install --path crates/ty --bin ty-kwonly
```

```bash
ty-kwonly check                         # report diagnostics
ty-kwonly check --fix                   # rewrite calls to pass arguments by keyword (safe)
ty-kwonly check --fix --unsafe-fixes    # also make the definitions keyword-only
```

`--unsafe-fixes` changes definitions, which breaks callers that ty can't resolve, such as code
outside the project or functions stored in containers. Review the result before committing it.

## Editor

The VS Code extension is in [`editors/vscode-ty-kwonly`](editors/vscode-ty-kwonly). On a function
definition, its **Make the parameters keyword-only and update all calls** quick fix changes the
definition and every call that ty finds in the project, in all files.

Other editors can start `ty-kwonly server` as a language server for Python files.
