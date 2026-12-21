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

- functions defined outside the project, and calls to them, because their definitions can't change;
- lambdas;
- the receiver of a method (`self` or `cls`);
- functions without parameters, or whose parameters are all keyword-only already;
- dunder methods other than `__init__`, because Python calls them positionally;
- property getters, setters, and deleters, and `functools.singledispatch` implementations;
- methods that override a method of a class defined outside the project.

## Fixes

The diagnostic on a call rewrites positional arguments as keyword arguments. This fix is safe: the
call binds its arguments to the same parameters before and after. The exception is a call that
passes a positional-only parameter, which is an error until the definition no longer marks the
parameter as positional-only, so that fix is unsafe.

The fix for a function definition depends on how much of its use ty can see.

When the function is defined inside another function, and every use of its name there is a call that
the call fix can rewrite, ty sees every caller. The fix inserts a `*` separator before the first
parameter that can be passed positionally, and removes existing `/` and `*` markers. It is safe, and
so are the calls' fixes, because they are applied together.

Otherwise, when the function has positional-only parameters and no `**kwargs`, the fix only removes
the `/` marker. This is safe: every call stays valid, and the calls' fixes become safe. Running the
fixes again offers the next fix.

Otherwise, the fix inserts the `*` separator and removes existing markers. It is unsafe: it breaks
callers that ty can't see and that still pass arguments positionally, such as callers outside the
project or callbacks.

No fix is available when the function also accepts `*args`, or when the call unpacks arguments with
`*`.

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
