## What it does

Checks for functions defined in the project whose parameters can be passed positionally, and for
calls that pass positional arguments to those functions.

## Why is this bad?

Positional arguments make a call depend on the order of the function's parameters. When the
parameters are reordered, or a new parameter is inserted, every positional call silently binds its
arguments to the wrong parameters. A call that passes arguments by keyword states which argument
belongs to which parameter, so it keeps working, or fails loudly, when the signature changes.

Making the parameters keyword-only (with a `*` separator) enforces this for every caller.

The rule ignores:

- functions defined outside the project, such as standard library and third-party functions, because
    their definitions can't be changed, and calls to them;
- lambdas;
- the receiver of a method (`self` or `cls`);
- functions without parameters, or whose parameters are all keyword-only already;
- dunder methods other than `__init__`, because Python calls them positionally;
- property getters, setters, and deleters, and `functools.singledispatch` implementations;
- methods that override a method of a class defined outside the project.

## Fixes

The diagnostic on a function definition inserts a `*` separator before the first parameter that can
be passed positionally, and removes existing `/` and `*` markers. This fix is unsafe: it breaks any
caller that ty can't resolve and that still passes arguments positionally, such as callers outside
the project or callbacks.

The diagnostic on a call rewrites positional arguments as keyword arguments. This fix is safe for
positional-or-keyword parameters, and unsafe for positional-only parameters, since the rewritten
call requires the rewritten definition.

Neither fix is available when the function also accepts `*args`, or when the call unpacks arguments
with `*`.

## Examples

```py
def f(a, b, c): ...  # error


f("a", "b", "c")  # error
```

Use instead:

```py
def f(*, a, b, c): ...


f(a="a", b="b", c="c")
```
