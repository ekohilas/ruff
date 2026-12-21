# Keyword-only functions

The `keyword-only-function` rule reports functions defined in the project whose parameters can be
passed positionally, and calls that pass positional arguments to them. Its fixes make the parameters
keyword-only and rewrite the calls to pass arguments by keyword. Because ty resolves each call to
the function it invokes, the calls are found and fixed even when they are in other modules, go
through methods, or construct a class.

```toml
[rules]
keyword-only-function = "warn"
```

## Functions

### Positional parameters

A function with positional parameters is reported, and so is each call that passes arguments
positionally. The definition's fix is unsafe because any caller that ty can't resolve breaks once
the parameters are keyword-only. The call's fix is safe: the call behaves the same before and after
the definition is fixed.

```py
def f(a, b, c): ...  # snapshot: keyword-only-function

f("a", "b", "c")  # snapshot: keyword-only-function
```

```snapshot
warning[keyword-only-function]: Function `f` accepts positional arguments for parameters `a`, `b`, and `c`
 --> src/mdtest_snippet.py:1:5
  |
1 | def f(a, b, c): ...  # snapshot: keyword-only-function
  |     ^
help: Make the parameters keyword-only
  |
  - def f(a, b, c): ...  # snapshot: keyword-only-function
1 + def f(*, a, b, c): ...  # snapshot: keyword-only-function
2 |
  |
note: This is an unsafe fix and may change runtime behavior

warning[keyword-only-function]: Call to `f` passes parameters `a`, `b`, and `c` positionally
 --> src/mdtest_snippet.py:3:3
  |
1 | def f(a, b, c): ...  # snapshot: keyword-only-function
  |     - `f` defined here
2 |
3 | f("a", "b", "c")  # snapshot: keyword-only-function
  |   ^^^^^^^^^^^^^
help: Pass the arguments by keyword
  |
2 |
  - f("a", "b", "c")  # snapshot: keyword-only-function
3 + f(a="a", b="b", c="c")  # snapshot: keyword-only-function
4 | def g(a): ...  # error: [keyword-only-function]
  |
```

A call that already passes every argument by keyword is fine, but the definition is still reported.

```py
def g(a): ...  # error: [keyword-only-function]

g(a=1)  # ok
```

### Calls in other modules

`lib.py`:

```py
def f(a, b): ...  # error: [keyword-only-function]
```

`main.py`:

```py
import lib
from lib import f

f(1, 2)  # snapshot: keyword-only-function
lib.f(1, b=2)  # snapshot: keyword-only-function
alias = f
alias(1, 2)  # error: [keyword-only-function]
```

```snapshot
warning[keyword-only-function]: Call to `f` passes parameters `a` and `b` positionally
 --> src/main.py:4:3
  |
4 | f(1, 2)  # snapshot: keyword-only-function
  |   ^^^^
  |
 ::: src/lib.py:1:5
  |
1 | def f(a, b): ...  # error: [keyword-only-function]
  |     - `f` defined here
help: Pass the arguments by keyword
  |
3 |
  - f(1, 2)  # snapshot: keyword-only-function
4 + f(a=1, b=2)  # snapshot: keyword-only-function
5 | lib.f(1, b=2)  # snapshot: keyword-only-function
  |

warning[keyword-only-function]: Call to `f` passes parameter `a` positionally
 --> src/main.py:5:7
  |
5 | lib.f(1, b=2)  # snapshot: keyword-only-function
  |       ^
  |
 ::: src/lib.py:1:5
  |
1 | def f(a, b): ...  # error: [keyword-only-function]
  |     - `f` defined here
help: Pass the arguments by keyword
  |
4 | f(1, 2)  # snapshot: keyword-only-function
  - lib.f(1, b=2)  # snapshot: keyword-only-function
5 + lib.f(a=1, b=2)  # snapshot: keyword-only-function
6 | alias = f
  |
```

### Default values

Parameters with default values are reported like any other parameter.

```py
def f(a=1, b=2): ...  # error: [keyword-only-function]

a = 1
b = 2
f(a, b)  # error: [keyword-only-function]
f(a=a, b=b)  # ok
```

### Keyword-only markers

The fix moves an existing `*` marker in front of the first positional parameter.

```py
def f(a, *, b): ...  # snapshot: keyword-only-function
```

```snapshot
warning[keyword-only-function]: Function `f` accepts positional arguments for parameter `a`
 --> src/mdtest_snippet.py:1:5
  |
1 | def f(a, *, b): ...  # snapshot: keyword-only-function
  |     ^
help: Make the parameters keyword-only
  |
  - def f(a, *, b): ...  # snapshot: keyword-only-function
1 + def f(*, a, b): ...  # snapshot: keyword-only-function
  |
note: This is an unsafe fix and may change runtime behavior
```

### Positional-only parameters

Removing the `/` marker can't break a call: every call that was valid stays valid, and binds its
arguments to the same parameters. So the fix for a definition with positional-only parameters first
removes the marker, and that fix is safe. Running the fixes again then offers the unsafe fix that
makes the parameters keyword-only.

Until the marker is removed, passing a positional-only parameter by keyword is an error, so the
call's fix is unsafe.

```py
def f(a, b, /, c): ...  # snapshot: keyword-only-function

f(1, 2, 3)  # snapshot: keyword-only-function
```

```snapshot
warning[keyword-only-function]: Function `f` accepts positional arguments for parameters `a`, `b`, and `c`
 --> src/mdtest_snippet.py:1:5
  |
1 | def f(a, b, /, c): ...  # snapshot: keyword-only-function
  |     ^
help: Allow the positional-only parameters to be passed by keyword
  |
  - def f(a, b, /, c): ...  # snapshot: keyword-only-function
1 + def f(a, b, c): ...  # snapshot: keyword-only-function
2 |
  |

warning[keyword-only-function]: Call to `f` passes parameters `a`, `b`, and `c` positionally
 --> src/mdtest_snippet.py:3:3
  |
1 | def f(a, b, /, c): ...  # snapshot: keyword-only-function
  |     - `f` defined here
2 |
3 | f(1, 2, 3)  # snapshot: keyword-only-function
  |   ^^^^^^^
help: Pass the arguments by keyword
  |
2 |
  - f(1, 2, 3)  # snapshot: keyword-only-function
3 + f(a=1, b=2, c=3)  # snapshot: keyword-only-function
4 | def g(a, /, **kwargs): ...  # snapshot: keyword-only-function
  |
note: This is an unsafe fix and may change runtime behavior
```

If the function also accepts `**kwargs`, removing the marker changes where `a=` goes: in
`g(1, a=2)`, `a=2` ends up in `kwargs` before the change, and raises a `TypeError` after it. So the
fix makes the parameters keyword-only in one unsafe step.

```py
def g(a, /, **kwargs): ...  # snapshot: keyword-only-function
```

```snapshot
warning[keyword-only-function]: Function `g` accepts positional arguments for parameter `a`
 --> src/mdtest_snippet.py:4:5
  |
4 | def g(a, /, **kwargs): ...  # snapshot: keyword-only-function
  |     ^
help: Make the parameters keyword-only
  |
3 | f(1, 2, 3)  # snapshot: keyword-only-function
  - def g(a, /, **kwargs): ...  # snapshot: keyword-only-function
4 + def g(*, a, **kwargs): ...  # snapshot: keyword-only-function
  |
note: This is an unsafe fix and may change runtime behavior
```

### Nested functions

A function defined inside another function can only be used in the enclosing function. If every use
is a call that can pass its arguments by keyword, ty sees and fixes every caller, so making the
parameters keyword-only is safe. The calls' fixes are safe too, even for positional-only parameters,
because they are applied together with the definition's fix.

```py
def outer():
    def inner(a, /, b): ...  # snapshot: keyword-only-function
    inner(1, 2)  # snapshot: keyword-only-function
```

```snapshot
warning[keyword-only-function]: Function `inner` accepts positional arguments for parameters `a` and `b`
 --> src/mdtest_snippet.py:2:9
  |
2 |     def inner(a, /, b): ...  # snapshot: keyword-only-function
  |         ^^^^^
help: Make the parameters keyword-only
  |
1 | def outer():
  -     def inner(a, /, b): ...  # snapshot: keyword-only-function
2 +     def inner(*, a, b): ...  # snapshot: keyword-only-function
3 |     inner(1, 2)  # snapshot: keyword-only-function
  |

warning[keyword-only-function]: Call to `inner` passes parameters `a` and `b` positionally
 --> src/mdtest_snippet.py:3:11
  |
2 |     def inner(a, /, b): ...  # snapshot: keyword-only-function
  |         ----- `inner` defined here
3 |     inner(1, 2)  # snapshot: keyword-only-function
  |           ^^^^
help: Pass the arguments by keyword
  |
2 |     def inner(a, /, b): ...  # snapshot: keyword-only-function
  -     inner(1, 2)  # snapshot: keyword-only-function
3 +     inner(a=1, b=2)  # snapshot: keyword-only-function
4 | def make():
  |
```

Once the function escapes, for example by being returned or stored, ty can't see its callers, and
the definition's fix is unsafe again.

```py
def make():
    def inner(a): ...  # snapshot: keyword-only-function
    inner(1)  # error: [keyword-only-function]
    return inner
```

```snapshot
warning[keyword-only-function]: Function `inner` accepts positional arguments for parameter `a`
 --> src/mdtest_snippet.py:5:9
  |
5 |     def inner(a): ...  # snapshot: keyword-only-function
  |         ^^^^^
help: Make the parameters keyword-only
  |
4 | def make():
  -     def inner(a): ...  # snapshot: keyword-only-function
5 +     def inner(*, a): ...  # snapshot: keyword-only-function
6 |     inner(1)  # error: [keyword-only-function]
  |
note: This is an unsafe fix and may change runtime behavior
```

### Keyword-only functions

Functions whose parameters are all keyword-only already, and functions without parameters, are fine.

```py
def f(*, a, b): ...
def g(): ...
def h(*args, **kwargs): ...

f(a=1, b=2)
g()
h(1, 2, a=3)
```

### Functions that accept `*args`

The parameters before `*args` can't be made keyword-only without moving them after `*args`, which
changes which arguments `*args` receives. The definition and its calls are reported without a fix.

```py
def f(a, *args): ...  # snapshot: keyword-only-function

f(1, 2, 3)  # snapshot: keyword-only-function
```

```snapshot
warning[keyword-only-function]: Function `f` accepts positional arguments for parameter `a`
 --> src/mdtest_snippet.py:1:5
  |
1 | def f(a, *args): ...  # snapshot: keyword-only-function
  |     ^
info: The parameters can't be made keyword-only automatically because the function also accepts `*args`

warning[keyword-only-function]: Call to `f` passes parameter `a` positionally
 --> src/mdtest_snippet.py:3:3
  |
1 | def f(a, *args): ...  # snapshot: keyword-only-function
  |     - `f` defined here
2 |
3 | f(1, 2, 3)  # snapshot: keyword-only-function
  |   ^
info: The arguments can't be passed by keyword automatically because the function also accepts `*args`
```

### Lambdas

Lambdas are ignored.

```py
f = lambda a, b: a + b
f(1, 2)

def call(func):  # error: [keyword-only-function]
    func(y=1, x=2)

call(lambda x, y: x + y)  # error: [keyword-only-function]
```

## Methods

### `self` and `cls`

The receiver of a method stays positional, because Python passes it implicitly.

```py
class C:
    def method(self, a): ...  # snapshot: keyword-only-function
    @classmethod
    def build(cls, a): ...  # snapshot: keyword-only-function
    @staticmethod
    def static(a): ...  # snapshot: keyword-only-function

c = C()
c.method(1)  # snapshot: keyword-only-function
C.build(1)  # snapshot: keyword-only-function
C.static(1)  # snapshot: keyword-only-function
```

```snapshot
warning[keyword-only-function]: Function `C.method` accepts positional arguments for parameter `a`
 --> src/mdtest_snippet.py:2:9
  |
2 |     def method(self, a): ...  # snapshot: keyword-only-function
  |         ^^^^^^
help: Make the parameters keyword-only
  |
1 | class C:
  -     def method(self, a): ...  # snapshot: keyword-only-function
2 +     def method(self, *, a): ...  # snapshot: keyword-only-function
3 |     @classmethod
  |
note: This is an unsafe fix and may change runtime behavior

warning[keyword-only-function]: Function `C.build` accepts positional arguments for parameter `a`
 --> src/mdtest_snippet.py:4:9
  |
4 |     def build(cls, a): ...  # snapshot: keyword-only-function
  |         ^^^^^
help: Make the parameters keyword-only
  |
3 |     @classmethod
  -     def build(cls, a): ...  # snapshot: keyword-only-function
4 +     def build(cls, *, a): ...  # snapshot: keyword-only-function
5 |     @staticmethod
  |
note: This is an unsafe fix and may change runtime behavior

warning[keyword-only-function]: Function `C.static` accepts positional arguments for parameter `a`
 --> src/mdtest_snippet.py:6:9
  |
6 |     def static(a): ...  # snapshot: keyword-only-function
  |         ^^^^^^
help: Make the parameters keyword-only
  |
5 |     @staticmethod
  -     def static(a): ...  # snapshot: keyword-only-function
6 +     def static(*, a): ...  # snapshot: keyword-only-function
7 |
  |
note: This is an unsafe fix and may change runtime behavior

warning[keyword-only-function]: Call to `C.method` passes parameter `a` positionally
 --> src/mdtest_snippet.py:9:10
  |
9 | c.method(1)  # snapshot: keyword-only-function
  |          ^
  |
 ::: src/mdtest_snippet.py:2:9
  |
2 |     def method(self, a): ...  # snapshot: keyword-only-function
  |         ------ `C.method` defined here
help: Pass the arguments by keyword
   |
8  | c = C()
   - c.method(1)  # snapshot: keyword-only-function
9  + c.method(a=1)  # snapshot: keyword-only-function
10 | C.build(1)  # snapshot: keyword-only-function
   |

warning[keyword-only-function]: Call to `C.build` passes parameter `a` positionally
  --> src/mdtest_snippet.py:10:9
   |
10 | C.build(1)  # snapshot: keyword-only-function
   |         ^
   |
  ::: src/mdtest_snippet.py:4:9
   |
 4 |     def build(cls, a): ...  # snapshot: keyword-only-function
   |         ----- `C.build` defined here
help: Pass the arguments by keyword
   |
9  | c.method(1)  # snapshot: keyword-only-function
   - C.build(1)  # snapshot: keyword-only-function
10 + C.build(a=1)  # snapshot: keyword-only-function
11 | C.static(1)  # snapshot: keyword-only-function
   |

warning[keyword-only-function]: Call to `C.static` passes parameter `a` positionally
  --> src/mdtest_snippet.py:11:10
   |
 6 |     def static(a): ...  # snapshot: keyword-only-function
   |         ------ `C.static` defined here
 7 |
 8 | c = C()
 9 | c.method(1)  # snapshot: keyword-only-function
10 | C.build(1)  # snapshot: keyword-only-function
11 | C.static(1)  # snapshot: keyword-only-function
   |          ^
help: Pass the arguments by keyword
   |
10 | C.build(1)  # snapshot: keyword-only-function
   - C.static(1)  # snapshot: keyword-only-function
11 + C.static(a=1)  # snapshot: keyword-only-function
12 | C.method(c, 1)  # snapshot: keyword-only-function
   |
```

When a method is called on the class with an explicit receiver, the receiver stays positional.

```py
C.method(c, 1)  # snapshot: keyword-only-function
```

```snapshot
warning[keyword-only-function]: Call to `C.method` passes parameter `a` positionally
  --> src/mdtest_snippet.py:12:13
   |
12 | C.method(c, 1)  # snapshot: keyword-only-function
   |             ^
   |
  ::: src/mdtest_snippet.py:2:9
   |
 2 |     def method(self, a): ...  # snapshot: keyword-only-function
   |         ------ `C.method` defined here
help: Pass the arguments by keyword
   |
11 | C.static(1)  # snapshot: keyword-only-function
   - C.method(c, 1)  # snapshot: keyword-only-function
12 + C.method(c, a=1)  # snapshot: keyword-only-function
   |
```

### Constructors

`__init__` is reported, and calls to the class are rewritten.

```py
class C:
    def __init__(self, arg): ...  # error: [keyword-only-function]

C(1)  # snapshot: keyword-only-function
```

```snapshot
warning[keyword-only-function]: Call to `C.__init__` passes parameter `arg` positionally
 --> src/mdtest_snippet.py:4:3
  |
2 |     def __init__(self, arg): ...  # error: [keyword-only-function]
  |         -------- `C.__init__` defined here
3 |
4 | C(1)  # snapshot: keyword-only-function
  |   ^
help: Pass the arguments by keyword
  |
3 |
  - C(1)  # snapshot: keyword-only-function
4 + C(arg=1)  # snapshot: keyword-only-function
  |
```

### Dunder methods

Other dunder methods are ignored, because Python calls them positionally: `a + b` calls
`a.__add__(b)`.

```py
class C:
    def __add__(self, other): ...
    def __eq__(self, other): ...
```

### Properties

Python calls property setters with a positional argument (`c.value = 1`), so they are ignored.

```py
class C:
    @property
    def value(self): ...
    @value.setter
    def value(self, new): ...
```

### Overrides of methods defined outside the project

Code outside the project calls these methods with the base class's signature, so they are ignored.

```py
import logging

class Handler(logging.Handler):
    def emit(self, record): ...
```

A method that overrides a method defined in the project is reported like any other method.

```py
class Base:
    def run(self, a): ...  # error: [keyword-only-function]

class Derived(Base):
    def run(self, a): ...  # error: [keyword-only-function]
```

## Calls

### Arguments that need parentheses

Parentheses around an argument are kept. A bare generator expression or assignment expression is
parenthesized, because `f(a=x for x in y)` is a syntax error.

```py
def f(a, b=0): ...  # error: [keyword-only-function]

f((1), (2))  # snapshot: keyword-only-function
f(x for x in [1])  # snapshot: keyword-only-function
f(y := 1)  # snapshot: keyword-only-function
```

```snapshot
warning[keyword-only-function]: Call to `f` passes parameters `a` and `b` positionally
 --> src/mdtest_snippet.py:3:4
  |
1 | def f(a, b=0): ...  # error: [keyword-only-function]
  |     - `f` defined here
2 |
3 | f((1), (2))  # snapshot: keyword-only-function
  |    ^^^^^^
help: Pass the arguments by keyword
  |
2 |
  - f((1), (2))  # snapshot: keyword-only-function
3 + f(a=(1), b=(2))  # snapshot: keyword-only-function
4 | f(x for x in [1])  # snapshot: keyword-only-function
  |

warning[keyword-only-function]: Call to `f` passes parameter `a` positionally
 --> src/mdtest_snippet.py:4:3
  |
1 | def f(a, b=0): ...  # error: [keyword-only-function]
  |     - `f` defined here
2 |
3 | f((1), (2))  # snapshot: keyword-only-function
4 | f(x for x in [1])  # snapshot: keyword-only-function
  |   ^^^^^^^^^^^^^^
help: Pass the arguments by keyword
  |
3 | f((1), (2))  # snapshot: keyword-only-function
  - f(x for x in [1])  # snapshot: keyword-only-function
4 + f(a=(x for x in [1]))  # snapshot: keyword-only-function
5 | f(y := 1)  # snapshot: keyword-only-function
  |

warning[keyword-only-function]: Call to `f` passes parameter `a` positionally
 --> src/mdtest_snippet.py:5:3
  |
1 | def f(a, b=0): ...  # error: [keyword-only-function]
  |     - `f` defined here
2 |
3 | f((1), (2))  # snapshot: keyword-only-function
4 | f(x for x in [1])  # snapshot: keyword-only-function
5 | f(y := 1)  # snapshot: keyword-only-function
  |   ^^^^^^
help: Pass the arguments by keyword
  |
4 | f(x for x in [1])  # snapshot: keyword-only-function
  - f(y := 1)  # snapshot: keyword-only-function
5 + f(a=(y := 1))  # snapshot: keyword-only-function
  |
```

### Unpacked arguments

Unpacked arguments can't be passed by keyword, so the call is reported without a fix.

```py
def f(a, b): ...  # error: [keyword-only-function]

args = (1, 2)
f(*args)  # snapshot: keyword-only-function
```

```snapshot
warning[keyword-only-function]: Call to `f` passes parameters `a` and `b` positionally
 --> src/mdtest_snippet.py:4:3
  |
1 | def f(a, b): ...  # error: [keyword-only-function]
  |     - `f` defined here
2 |
3 | args = (1, 2)
4 | f(*args)  # snapshot: keyword-only-function
  |   ^^^^^
info: The arguments can't be passed by keyword automatically because the call unpacks arguments with `*`
```

### Functions defined outside the project

Calls to functions defined outside the project, such as built-in, standard library, and third-party
functions, are ignored.

```py
import re

print("a", "b")
re.sub("a", "b", "c")
```

### Suppression comments

```py
def f(a): ...  # ty: ignore[keyword-only-function]

f(1)  # ty: ignore[keyword-only-function]
```
