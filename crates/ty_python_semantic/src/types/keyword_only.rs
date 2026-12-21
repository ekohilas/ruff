//! The `keyword-only-function` rule.
//!
//! The rule asks for every function defined in the project to take its parameters as
//! keyword-only parameters, and for every call to such a function to pass its arguments by
//! keyword:
//!
//! ```python
//! def f(a, b, c): ...       # Before: `f` accepts positional arguments.
//!
//! f("a", "b", "c")
//!
//! def f(*, a, b, c): ...    # After: `f` only accepts keyword arguments.
//!
//! f(a="a", b="b", c="c")
//! ```
//!
//! A purely syntactic linter can rewrite the definition, but it can't find the calls in other
//! modules, and it can't tell which parameter a positional argument binds to once methods,
//! constructors, imports, and aliases are involved. This rule uses ty's call binding to resolve
//! each call to the function it invokes, so the definition and all resolvable calls can be fixed
//! together, across files.
//!
//! The rule reports two kinds of diagnostics:
//!
//! * One on each candidate function definition. Its fix inserts a `*` separator before the first
//!   parameter that callers can pass positionally, and removes the existing `/` and `*` markers.
//!   The fix is unsafe because it breaks every caller that still passes those parameters
//!   positionally and that ty can't resolve (for example a callback stored in a container, or a
//!   caller outside of the project).
//! * One on each call that passes positional arguments to a candidate function. Its fix rewrites
//!   those arguments as keyword arguments. The fix is safe when the parameters are
//!   positional-or-keyword parameters, because the call behaves the same before and after the
//!   definition is rewritten. It is unsafe for positional-only parameters, because the rewritten
//!   call only works once the definition is rewritten too.

use ruff_db::diagnostic::{Annotation, Diagnostic, DiagnosticId, Span};
use ruff_db::files::File;
use ruff_db::parsed::{ParsedModuleRef, parsed_module};
use ruff_db::source::source_text;
use ruff_diagnostics::{Edit, Fix};
use ruff_python_ast::helpers::is_dunder;
use ruff_python_ast::name::Name;
use ruff_python_ast::token::parenthesized_range;
use ruff_python_ast::visitor::source_order::{self, SourceOrderVisitor};
use ruff_python_ast::{self as ast, AnyNodeRef, Expr};
use ruff_python_trivia::{SimpleTokenKind, SimpleTokenizer};
use ruff_text_size::{Ranged, TextRange, TextSize};
use ty_python_core::definition::{Definition, DefinitionKind};
use ty_python_core::scope::{NodeWithScopeKind, NodeWithScopeRef};
use ty_python_core::{ProgramFile, place_table, semantic_index};

use crate::lint::{Level, LintId, LintStatus};
use crate::suppression::suppressions;
use crate::types::TypeCheckDiagnostics;
use crate::types::class::ClassLiteral;
use crate::types::class_base::ClassBase;
use crate::types::ide_support::{
    active_call_binding, call_signature_type, full_type_bindings_for_call,
};
use crate::types::infer::original_class_type;
use crate::{Db, SemanticModel, declare_lint};

declare_lint! {
    #[doc = include_str!("../../resources/lint_docs/keyword-only-function.md")]
    pub static KEYWORD_ONLY_FUNCTION = {
        summary: "detects functions that accept positional arguments, and calls that pass them",
        status: LintStatus::preview("0.0.0"),
        default_level: Level::Ignore,
    }
}

/// A function defined in the project whose parameters can still be passed positionally.
///
/// The receiver of a method (`self` or `cls`) is not one of these parameters: it stays
/// positional, because Python passes it implicitly.
#[derive(Debug, Clone, PartialEq, Eq, get_size2::GetSize, salsa::SalsaValue)]
pub(crate) struct KeywordOnlyCandidate {
    /// The parameters that callers can pass positionally, in source order.
    parameters: Box<[Name]>,

    /// Whether the function is a method with a receiver (`self` or `cls`) that stays positional.
    has_receiver: bool,

    /// Whether the definition can be rewritten so that the parameters become keyword-only.
    definition_fix: DefinitionFix,
}

impl KeywordOnlyCandidate {
    /// Returns `true` if callers should pass the parameter called `name` by keyword.
    fn contains(&self, name: &str) -> bool {
        self.parameters.iter().any(|parameter| parameter == name)
    }
}

/// Whether a candidate function's definition can be rewritten automatically.
#[derive(Debug, Clone, Copy, PartialEq, Eq, get_size2::GetSize, salsa::SalsaValue)]
enum DefinitionFix {
    /// Inserting a `*` separator makes the parameters keyword-only without changing anything else.
    Available,

    /// The function also accepts `*args`. Making the parameters before `*args` keyword-only
    /// would require moving them after `*args`, and would change which arguments `*args`
    /// receives at every call, so neither the definition nor its calls are rewritten.
    ///
    /// ```python
    /// def f(a, *args): ...
    /// ```
    VariadicPositional,
}

/// Returns the candidate information for the function defined by `definition`, or `None` if the
/// rule doesn't apply to that function.
///
/// The rule ignores:
///
/// * functions outside the project (standard library, third-party packages, and stubs), because
///   their definitions can't be changed;
/// * functions without any parameter that can be passed positionally (other than a method's
///   receiver);
/// * dunder methods other than `__init__`, because Python and the standard library call them
///   positionally (`a + b` calls `a.__add__(b)`);
/// * functions whose decorator makes Python or the standard library pass arguments
///   positionally, such as property setters and `functools.singledispatch` implementations;
/// * methods that override a method of a class defined outside the project, because code
///   outside the project calls them with the base class's signature.
#[salsa::tracked(returns(ref), heap_size=ruff_memory_usage::heap_size)]
pub(crate) fn keyword_only_candidate<'db>(
    db: &'db dyn Db,
    definition: Definition<'db>,
) -> Option<KeywordOnlyCandidate> {
    let DefinitionKind::Function(function_kind) = definition.kind(db) else {
        return None;
    };

    let file = definition.file(db);
    if !is_project_source_file(db, file) {
        return None;
    }

    let module = parsed_module(db, definition.python_file(db)).load(db);
    let function = function_kind.node(&module);
    let name = function.name.as_str();

    if is_dunder(name) && name != "__init__" {
        return None;
    }

    if function
        .decorator_list
        .iter()
        .any(|decorator| passes_arguments_positionally(&decorator.expression))
    {
        return None;
    }

    let program_file = definition.program_file(db);
    let index = semantic_index(db, program_file);
    let body_scope = index.node_scope(NodeWithScopeRef::Function(function));
    let enclosing_class = index.class_definition_of_method(db, body_scope);

    let has_receiver = enclosing_class.is_some() && !is_staticmethod(function);
    let parameters = positional_parameters(function, usize::from(has_receiver));
    if parameters.is_empty() {
        return None;
    }

    if name != "__init__"
        && let Some(class_definition) = enclosing_class
        && overrides_external_method(db, class_definition, &function.name.id)
    {
        return None;
    }

    let definition_fix = if function.parameters.vararg.is_some() {
        DefinitionFix::VariadicPositional
    } else {
        DefinitionFix::Available
    };

    Some(KeywordOnlyCandidate {
        parameters: parameters
            .iter()
            .map(|parameter| parameter.name().id.clone())
            .collect(),
        has_receiver,
        definition_fix,
    })
}

/// Returns `true` if `file` is a Python source file that is part of the project, as opposed to a
/// stub, a standard library module, or a third-party package.
fn is_project_source_file(db: &dyn Db, file: File) -> bool {
    !file.is_stub(db) && db.should_check_file(file)
}

/// Returns the parameters of `function` that callers can pass positionally, skipping the first
/// `receiver_count` of them (a method's `self` or `cls`).
fn positional_parameters(
    function: &ast::StmtFunctionDef,
    receiver_count: usize,
) -> Vec<&ast::ParameterWithDefault> {
    let parameters = &function.parameters;
    parameters
        .posonlyargs
        .iter()
        .chain(&parameters.args)
        .skip(receiver_count)
        .collect()
}

/// Returns the last segment of a decorator expression, ignoring any call:
/// `functools.singledispatch` → `singledispatch`, `app.route("/")` → `route`.
fn decorator_name(decorator: &Expr) -> Option<&str> {
    match decorator {
        Expr::Name(name) => Some(name.id.as_str()),
        Expr::Attribute(attribute) => Some(attribute.attr.as_str()),
        Expr::Call(call) => decorator_name(&call.func),
        _ => None,
    }
}

/// Returns `true` if `function` is decorated with `@staticmethod`.
fn is_staticmethod(function: &ast::StmtFunctionDef) -> bool {
    function
        .decorator_list
        .iter()
        .any(|decorator| decorator_name(&decorator.expression) == Some("staticmethod"))
}

/// Returns `true` for decorators whose functions Python or the standard library calls with
/// positional arguments, so making their parameters keyword-only would break them.
///
/// ```python
/// class C:
///     @property
///     def value(self): ...
///
///     @value.setter
///     def value(self, new): ...  # `c.value = 1` calls this with a positional argument.
/// ```
fn passes_arguments_positionally(decorator: &Expr) -> bool {
    matches!(
        decorator_name(decorator),
        Some(
            "property"
                | "cached_property"
                | "setter"
                | "getter"
                | "deleter"
                | "singledispatch"
                | "singledispatchmethod"
                | "register"
        )
    )
}

/// Returns `true` if a base class defined outside the project also defines `name`.
///
/// Changing the signature of such a method would make it incompatible with the base class,
/// whose callers (for example in the standard library) pass arguments positionally:
///
/// ```python
/// class MyHandler(logging.Handler):
///     def emit(self, record): ...  # `logging` calls `handler.emit(record)`.
/// ```
fn overrides_external_method(db: &dyn Db, class_definition: Definition<'_>, name: &Name) -> bool {
    let Some(class) = original_class_type(db, class_definition).and_then(ClassLiteral::as_static)
    else {
        return false;
    };

    class.iter_mro(db, None).skip(1).any(|base| {
        let ClassBase::Class(base) = base else {
            return false;
        };
        let Some(base) = base.class_literal(db).as_static() else {
            return false;
        };
        if is_project_source_file(db, base.file(db)) {
            return false;
        }
        let table = place_table(db, base.body_scope(db));
        table.symbol_id(name).is_some_and(|id| {
            let symbol = table.symbol(id);
            symbol.is_bound() || symbol.is_declared()
        })
    })
}

/// Reports `keyword-only-function` diagnostics for the function definitions and calls in `file`.
pub(crate) fn check_keyword_only_functions(
    db: &dyn Db,
    file: ProgramFile<'_>,
    diagnostics: &mut TypeCheckDiagnostics,
) {
    let source_file = file.file(db);
    let lint = LintId::of(&KEYWORD_ONLY_FUNCTION);
    let Some(severity) = db.rule_selection(source_file).severity(lint) else {
        return;
    };
    if !is_project_source_file(db, source_file) {
        return;
    }

    let python_file = file.python_file(db);
    let module = parsed_module(db, python_file).load(db);
    let source = source_text(db, source_file);

    let mut collector = FunctionsAndCalls::default();
    collector.visit_body(module.suite());

    let reporter = Reporter {
        db,
        file: source_file,
        python_file,
        lint,
        severity,
    };

    let index = semantic_index(db, file);
    for function in collector.functions {
        let definition = index.expect_single_definition(db, function);
        if let Some(candidate) = keyword_only_candidate(db, definition) {
            let diagnostic =
                definition_diagnostic(&reporter, source.as_str(), function, definition, candidate);
            reporter.push(diagnostics, diagnostic);
        }
    }

    let model = SemanticModel::new(db, file);
    for call in collector.calls {
        if let Some(diagnostic) = call_diagnostic(&reporter, &model, &module, call) {
            reporter.push(diagnostics, diagnostic);
        }
    }
}

/// Collects the function definitions and call expressions of a module.
#[derive(Default)]
struct FunctionsAndCalls<'ast> {
    functions: Vec<&'ast ast::StmtFunctionDef>,
    calls: Vec<&'ast ast::ExprCall>,
}

impl<'ast> SourceOrderVisitor<'ast> for FunctionsAndCalls<'ast> {
    fn visit_stmt(&mut self, stmt: &'ast ast::Stmt) {
        if let ast::Stmt::FunctionDef(function) = stmt {
            self.functions.push(function);
        }
        source_order::walk_stmt(self, stmt);
    }

    fn visit_expr(&mut self, expr: &'ast Expr) {
        if let Expr::Call(call) = expr {
            self.calls.push(call);
        }
        source_order::walk_expr(self, expr);
    }
}

/// Creates `keyword-only-function` diagnostics for one file, honoring suppression comments.
struct Reporter<'db> {
    db: &'db dyn Db,
    file: File,
    python_file: ruff_db::PythonFile<'db>,
    lint: LintId,
    severity: ruff_db::diagnostic::Severity,
}

impl Reporter<'_> {
    /// Creates a diagnostic whose primary annotation covers `range`.
    fn diagnostic(&self, range: TextRange, message: String) -> Diagnostic {
        let mut diagnostic =
            Diagnostic::new(DiagnosticId::Lint(self.lint.name()), self.severity, message);
        diagnostic.annotate(Annotation::primary(Span::from(self.file).with_range(range)));
        diagnostic
    }

    /// Adds `diagnostic` to `diagnostics`, unless a suppression comment covers it.
    fn push(&self, diagnostics: &mut TypeCheckDiagnostics, diagnostic: Diagnostic) {
        let range = diagnostic
            .primary_span()
            .and_then(|span| span.range())
            .unwrap_or_default();
        if let Some(suppression) =
            suppressions(self.db, self.python_file).find_suppression(range, self.lint)
        {
            diagnostics.mark_used(suppression.id());
            return;
        }
        diagnostics.push(diagnostic);
    }
}

/// Creates the diagnostic for a candidate function definition.
fn definition_diagnostic(
    reporter: &Reporter,
    source: &str,
    function: &ast::StmtFunctionDef,
    definition: Definition<'_>,
    candidate: &KeywordOnlyCandidate,
) -> Diagnostic {
    let names = format_names(&candidate.parameters);
    let function_name = function_display_name(reporter.db, definition);
    let mut diagnostic = reporter.diagnostic(
        function.name.range(),
        format!("Function `{function_name}` accepts positional arguments for {names}"),
    );

    match candidate.definition_fix {
        DefinitionFix::Available => {
            if definition_fix_is_safe(reporter.db, definition) {
                if let Some(fix) = definition_fix(source, function, candidate).and_then(safe_fix) {
                    diagnostic.help("Make the parameters keyword-only");
                    diagnostic.set_fix(fix);
                }
            } else if let Some(edit) = positional_only_marker_removal(source, function, candidate) {
                // Removing `/` first keeps every call working and makes the calls' fixes safe.
                // The next run then offers the fix that makes the parameters keyword-only.
                diagnostic.help("Allow the positional-only parameters to be passed by keyword");
                diagnostic.set_fix(Fix::safe_edit(edit));
            } else if let Some(fix) =
                definition_fix(source, function, candidate).and_then(unsafe_fix)
            {
                diagnostic.help("Make the parameters keyword-only");
                diagnostic.set_fix(fix);
            }
        }
        DefinitionFix::VariadicPositional => {
            diagnostic.info(
                "The parameters can't be made keyword-only automatically \
                 because the function also accepts `*args`",
            );
        }
    }

    diagnostic
}

/// Returns the edits that make the candidate parameters of `function` keyword-only.
///
/// ```python
/// def f(a, b, /, c, *, d): ...  # before
/// def f(*, a, b, c, d): ...     # after
/// ```
fn definition_fix(
    source: &str,
    function: &ast::StmtFunctionDef,
    candidate: &KeywordOnlyCandidate,
) -> Option<Vec<Edit>> {
    let receiver_count = usize::from(candidate.has_receiver);
    let parameters = &function.parameters;
    let positional = positional_parameters(function, 0);
    let first = positional.get(receiver_count)?;
    let last = positional.last()?;

    let mut edits = vec![Edit::insertion("*, ".to_string(), first.start())];

    // The end of the last parameter or marker that stays in the parameter list.
    let mut anchor = last.end();

    // Remove the `/` marker, unless only the receiver is positional-only:
    // `def f(self, /, a)` becomes `def f(self, /, *, a)`.
    if parameters.posonlyargs.len() > receiver_count
        && let Some(last_posonly) = parameters.posonlyargs.last()
    {
        let slash_end = marker_end(source, last_posonly.end(), SimpleTokenKind::Slash)?;
        edits.push(Edit::deletion(last_posonly.end(), slash_end));
        if parameters.args.is_empty() {
            anchor = slash_end;
        }
    }

    // Remove the bare `*` marker that precedes existing keyword-only parameters:
    // `def f(a, *, b)` becomes `def f(*, a, b)`.
    if !parameters.kwonlyargs.is_empty() && parameters.vararg.is_none() {
        let star_end = marker_end(source, anchor, SimpleTokenKind::Star)?;
        edits.push(Edit::deletion(anchor, star_end));
    }

    Some(edits)
}

/// Returns the edit that removes the `/` marker from the parameters of `function`, if the
/// candidate has positional-only parameters and removing the marker can't change what a call
/// does.
///
/// ```python
/// def f(a, b, /, c): ...  # before
/// def f(a, b, c): ...     # after
/// ```
///
/// Every call that was valid before is still valid and binds its arguments to the same
/// parameters. The only exception is a function that also accepts `**kwargs`, where
/// `f(1, 2, 3, a=4)` passes `a=4` in `kwargs` before the edit and raises a `TypeError` after it.
fn positional_only_marker_removal(
    source: &str,
    function: &ast::StmtFunctionDef,
    candidate: &KeywordOnlyCandidate,
) -> Option<Edit> {
    let parameters = &function.parameters;
    if parameters.kwarg.is_some()
        || parameters.posonlyargs.len() <= usize::from(candidate.has_receiver)
    {
        return None;
    }
    let last_posonly = parameters.posonlyargs.last()?;
    let slash_end = marker_end(source, last_posonly.end(), SimpleTokenKind::Slash)?;
    Some(Edit::deletion(last_posonly.end(), slash_end))
}

/// Returns the end of the `, <marker>` tokens that follow `offset` in a parameter list.
fn marker_end(source: &str, offset: TextSize, marker: SimpleTokenKind) -> Option<TextSize> {
    let mut tokens = SimpleTokenizer::starts_at(offset, source).skip_trivia();
    let comma = tokens.next()?;
    if comma.kind() != SimpleTokenKind::Comma {
        return None;
    }
    let token = tokens.next()?;
    (token.kind() == marker).then(|| token.end())
}

/// A positional argument that the call fix rewrites as a keyword argument.
struct Conversion<'ast> {
    argument: &'ast Expr,
    parameter: Name,
}

/// A call that passes positional arguments to a candidate function.
struct CallAnalysis<'db> {
    /// The definition of the function that the call invokes.
    function: Definition<'db>,

    /// The range covering the positional arguments that fill the candidate's parameters.
    range: TextRange,

    /// The candidate's parameters that the call fills positionally, in order.
    parameters: Vec<Name>,

    /// The edits that pass the arguments by keyword, or why there are none.
    fix: Result<CallFix, &'static str>,
}

/// The edits that rewrite a call's positional arguments as keyword arguments.
struct CallFix {
    edits: Vec<Edit>,

    /// Whether one of the rewritten arguments fills a positional-only parameter. Such a call
    /// only works once the definition is rewritten too.
    binds_positional_only: bool,
}

/// Analyzes a call, returning `None` unless it passes positional arguments to a candidate
/// function.
fn analyze_call<'db>(
    model: &SemanticModel<'db>,
    module: &ParsedModuleRef,
    call: &ast::ExprCall,
) -> Option<CallAnalysis<'db>> {
    if call.arguments.args.is_empty() {
        return None;
    }

    let db = model.db();
    let callable = call_signature_type(model, call)?;
    let bindings = full_type_bindings_for_call(model, callable, call);
    let binding = active_call_binding(&bindings)?;
    let signature = &binding.signature;
    let function_definition = signature.definition()?;
    let candidate = keyword_only_candidate(db, function_definition).as_ref()?;

    let matches = binding.argument_matches();
    if matches.len() != call.arguments.len() {
        return None;
    }

    let mut conversions = Vec::new();
    // The candidate's parameters that the call fills positionally, in order.
    let mut positional_names: Vec<Name> = Vec::new();
    // The range covering the reported arguments.
    let mut range: Option<TextRange> = None;
    // Whether the fix would leave a positional argument after a keyword argument.
    let mut positional_after_keyword = false;
    // Whether an unpacked argument (`*args`) fills one of the candidate's parameters.
    let mut unpacked = false;
    let mut needs_definition_fix = false;

    for (argument_index, argument) in call.arguments.iter_source_order().enumerate() {
        let ast::ArgOrKeyword::Arg(argument) = argument else {
            continue;
        };
        let matched = &matches[argument_index];
        let candidate_parameters: Vec<_> = matched
            .parameters
            .iter()
            .filter_map(|matched| {
                let parameter = signature.parameters().get(matched.index)?;
                if parameter.is_variadic() || parameter.is_keyword_variadic() {
                    return None;
                }
                let name = parameter.name()?;
                candidate
                    .contains(name)
                    .then(|| (name.clone(), parameter.is_positional_only()))
            })
            .collect();

        if candidate_parameters.is_empty() {
            // A positional argument that stays positional, such as the explicit receiver in
            // `C.method(instance, 1)`.
            positional_after_keyword |= !conversions.is_empty();
            continue;
        }

        range = Some(range.map_or(argument.range(), |range| range.cover(argument.range())));
        for (name, _) in &candidate_parameters {
            if !positional_names.contains(name) {
                positional_names.push(name.clone());
            }
        }

        match candidate_parameters.as_slice() {
            [(parameter, is_positional_only)] if !argument.is_starred_expr() => {
                needs_definition_fix |= is_positional_only;
                conversions.push(Conversion {
                    argument,
                    parameter: parameter.clone(),
                });
            }
            _ => unpacked = true,
        }
    }

    let range = range?;

    let fix = if candidate.definition_fix == DefinitionFix::VariadicPositional {
        Err("The arguments can't be passed by keyword automatically \
             because the function also accepts `*args`")
    } else if unpacked {
        Err("The arguments can't be passed by keyword automatically \
             because the call unpacks arguments with `*`")
    } else if positional_after_keyword {
        Err("The arguments can't be passed by keyword automatically \
             because a positional argument would follow a keyword argument")
    } else {
        let source = source_text(db, model.file());
        let edits: Vec<_> = conversions
            .iter()
            .map(|conversion| keyword_argument_edit(db, source.as_str(), module, call, conversion))
            .collect();
        if edits.is_empty() {
            return None;
        }
        Ok(CallFix {
            edits,
            binds_positional_only: needs_definition_fix,
        })
    };

    Some(CallAnalysis {
        function: function_definition,
        range,
        parameters: positional_names,
        fix,
    })
}

/// Creates the diagnostic for a call that passes positional arguments to a candidate function.
fn call_diagnostic(
    reporter: &Reporter,
    model: &SemanticModel,
    module: &ParsedModuleRef,
    call: &ast::ExprCall,
) -> Option<Diagnostic> {
    let db = model.db();
    let analysis = analyze_call(model, module, call)?;
    let function_name = function_display_name(db, analysis.function);
    let names = format_names(&analysis.parameters);
    let mut diagnostic = reporter.diagnostic(
        analysis.range,
        format!("Call to `{function_name}` passes {names} positionally"),
    );

    let definition_module = parsed_module(db, analysis.function.python_file(db)).load(db);
    let definition_range = analysis.function.focus_range(db, &definition_module);
    diagnostic.annotate(
        Annotation::secondary(
            Span::from(definition_range.file()).with_range(definition_range.range()),
        )
        .message(format_args!("`{function_name}` defined here")),
    );

    match analysis.fix {
        Ok(CallFix {
            edits,
            binds_positional_only,
        }) => {
            let mut edits = edits.into_iter();
            if let Some(first_edit) = edits.next() {
                // A keyword argument for a positional-only parameter is an error until the
                // definition is rewritten. That only happens in the same run if the
                // definition's fix is safe too.
                let fix = if binds_positional_only && !definition_fix_is_safe(db, analysis.function)
                {
                    Fix::unsafe_edits(first_edit, edits)
                } else {
                    Fix::safe_edits(first_edit, edits)
                };
                diagnostic.help("Pass the arguments by keyword");
                diagnostic.set_fix(fix);
            }
        }
        Err(reason) => diagnostic.info(reason),
    }

    Some(diagnostic)
}

/// The fix for a candidate function's definition.
pub struct KeywordOnlyDefinitionFix<'db> {
    /// The definition of the function.
    pub definition: Definition<'db>,

    /// The edits that make the function's parameters keyword-only.
    pub edits: Vec<Edit>,
}

/// Returns the fix that makes the parameters of `function`, defined in `file`, keyword-only.
///
/// Returns `None` if the `keyword-only-function` rule doesn't apply to the function, or if its
/// definition can't be fixed automatically.
pub fn keyword_only_definition_fix<'db>(
    db: &'db dyn Db,
    file: ProgramFile<'db>,
    function: &ast::StmtFunctionDef,
) -> Option<KeywordOnlyDefinitionFix<'db>> {
    let definition = semantic_index(db, file).expect_single_definition(db, function);
    let candidate = keyword_only_candidate(db, definition).as_ref()?;
    if candidate.definition_fix != DefinitionFix::Available {
        return None;
    }
    let source = source_text(db, file.file(db));
    let edits = definition_fix(source.as_str(), function, candidate)?;
    Some(KeywordOnlyDefinitionFix { definition, edits })
}

/// Returns the edits that rewrite the positional arguments of `call`, in `file`, as keyword
/// arguments.
///
/// Returns `None` unless the call invokes the function defined by `function` and its arguments
/// can be passed by keyword automatically.
pub fn keyword_only_call_edits(
    db: &dyn Db,
    file: ProgramFile<'_>,
    call: &ast::ExprCall,
    function: Definition<'_>,
) -> Option<Vec<Edit>> {
    let module = parsed_module(db, file.python_file(db)).load(db);
    let model = SemanticModel::new(db, file);
    let analysis = analyze_call(&model, &module, call)?;
    if analysis.function != function {
        return None;
    }
    Some(analysis.fix.ok()?.edits)
}

/// Returns the edit that turns a positional argument into a keyword argument.
///
/// Parentheses around the argument are kept. A bare generator expression or assignment
/// expression needs new parentheses, because `f(a=x for x in y)` and `f(a=b := 1)` are syntax
/// errors.
fn keyword_argument_edit(
    db: &dyn Db,
    source: &str,
    module: &ParsedModuleRef,
    call: &ast::ExprCall,
    conversion: &Conversion,
) -> Edit {
    let argument = conversion.argument;
    let parameter = &conversion.parameter;
    let parenthesized = parenthesized_range(
        argument.into(),
        AnyNodeRef::from(&call.arguments),
        module.tokens(db),
    );

    match parenthesized {
        Some(range) => Edit::insertion(format!("{parameter}="), range.start()),
        None if matches!(argument, Expr::Generator(_) | Expr::Named(_)) => Edit::range_replacement(
            format!("{parameter}=({})", &source[argument.range()]),
            argument.range(),
        ),
        None => Edit::insertion(format!("{parameter}="), argument.start()),
    }
}

fn safe_fix(edits: Vec<Edit>) -> Option<Fix> {
    let mut edits = edits.into_iter();
    Some(Fix::safe_edits(edits.next()?, edits))
}

fn unsafe_fix(edits: Vec<Edit>) -> Option<Fix> {
    let mut edits = edits.into_iter();
    Some(Fix::unsafe_edits(edits.next()?, edits))
}

/// Returns `true` if making the candidate's parameters keyword-only can't break any caller,
/// because ty can see, and fix, every use of the function.
///
/// That is the case for an undecorated function defined inside another function, whose name is
/// only ever used as the callee of calls that the call fix can rewrite:
///
/// ```python
/// def outer():
///     def inner(a, b): ...
///
///     inner(1, b=2)  # Rewritten to `inner(a=1, b=2)` in the same run.
/// ```
///
/// Any other use of the name, such as `return inner` or `callbacks.append(inner)`, lets the
/// function escape to callers that ty can't see. Functions at module level and methods can be
/// imported or overridden elsewhere, so their definitions are never safe to rewrite.
#[salsa::tracked(returns(copy))]
fn definition_fix_is_safe<'db>(db: &'db dyn Db, definition: Definition<'db>) -> bool {
    let Some(candidate) = keyword_only_candidate(db, definition) else {
        return false;
    };
    if candidate.definition_fix != DefinitionFix::Available {
        return false;
    }
    let DefinitionKind::Function(function_kind) = definition.kind(db) else {
        return false;
    };
    let NodeWithScopeKind::Function(enclosing) = definition.scope(db).node(db) else {
        return false;
    };

    let module = parsed_module(db, definition.python_file(db)).load(db);
    let function = function_kind.node(&module);
    if !function.decorator_list.is_empty() {
        return false;
    }

    let mut uses = NameUses {
        name: &function.name.id,
        function,
        calls: Vec::new(),
        escapes: false,
    };
    uses.visit_body(&enclosing.node(&module).body);
    if uses.escapes {
        return false;
    }

    let model = SemanticModel::new(db, definition.program_file(db));
    uses.calls
        .iter()
        .all(|call| match analyze_call(&model, &module, call) {
            Some(analysis) => analysis.function == definition && analysis.fix.is_ok(),
            // The call passes no positional argument to the function.
            None => call.arguments.args.is_empty(),
        })
}

/// Finds the uses of a nested function's name in the body of its enclosing function.
///
/// The search ignores scopes: a nested scope that rebinds the name still counts its uses. That
/// only makes the analysis more conservative.
struct NameUses<'a, 'ast> {
    name: &'a Name,
    function: &'ast ast::StmtFunctionDef,
    /// The calls whose callee is the name.
    calls: Vec<&'ast ast::ExprCall>,
    /// Whether the name is used in any other way, rebound, or reachable through `locals()` and
    /// similar functions.
    escapes: bool,
}

impl<'ast> SourceOrderVisitor<'ast> for NameUses<'_, 'ast> {
    fn visit_stmt(&mut self, stmt: &'ast ast::Stmt) {
        match stmt {
            ast::Stmt::FunctionDef(function) if std::ptr::eq(function, self.function) => {}
            ast::Stmt::FunctionDef(ast::StmtFunctionDef { name, .. })
            | ast::Stmt::ClassDef(ast::StmtClassDef { name, .. }) => {
                self.escapes |= name.id == *self.name;
            }
            ast::Stmt::Global(ast::StmtGlobal { names, .. })
            | ast::Stmt::Nonlocal(ast::StmtNonlocal { names, .. }) => {
                self.escapes |= names.iter().any(|name| name.id == *self.name);
            }
            ast::Stmt::Import(ast::StmtImport { names, .. })
            | ast::Stmt::ImportFrom(ast::StmtImportFrom { names, .. }) => {
                self.escapes |= names.iter().any(|alias| {
                    alias.asname.as_ref().unwrap_or(&alias.name).id == *self.name
                        || alias.name.id == *self.name
                });
            }
            _ => {}
        }
        source_order::walk_stmt(self, stmt);
    }

    fn visit_expr(&mut self, expr: &'ast Expr) {
        match expr {
            Expr::Call(call) => {
                if let Expr::Name(callee) = call.func.as_ref() {
                    if callee.id == *self.name {
                        self.calls.push(call);
                        self.visit_arguments(&call.arguments);
                        return;
                    }
                    // These functions expose local variables by name.
                    self.escapes |= matches!(
                        callee.id.as_str(),
                        "locals" | "vars" | "globals" | "eval" | "exec"
                    );
                }
            }
            Expr::Name(name) => self.escapes |= name.id == *self.name,
            _ => {}
        }
        source_order::walk_expr(self, expr);
    }

    fn visit_pattern(&mut self, pattern: &'ast ast::Pattern) {
        self.escapes |= match pattern {
            ast::Pattern::MatchAs(ast::PatternMatchAs { name, .. })
            | ast::Pattern::MatchStar(ast::PatternMatchStar { name, .. }) => {
                name.as_ref().is_some_and(|name| name.id == *self.name)
            }
            ast::Pattern::MatchMapping(mapping) => mapping.items.iter().any(
                |item| matches!(item, ast::MappingPatternItem::Rest(rest) if rest.id == *self.name),
            ),
            _ => false,
        };
        source_order::walk_pattern(self, pattern);
    }

    fn visit_except_handler(&mut self, handler: &'ast ast::ExceptHandler) {
        let ast::ExceptHandler::ExceptHandler(handler_inner) = handler;
        self.escapes |= handler_inner
            .name
            .as_ref()
            .is_some_and(|name| name.id == *self.name);
        source_order::walk_except_handler(self, handler);
    }
}

/// Returns the name of the function defined by `definition`, qualified with its class for
/// methods (`C.method`).
fn function_display_name(db: &dyn Db, definition: Definition<'_>) -> String {
    let name = definition.name(db).unwrap_or_default();
    let program_file = definition.program_file(db);
    let index = semantic_index(db, program_file);
    let module = parsed_module(db, definition.python_file(db)).load(db);
    let class_name = match definition.kind(db) {
        DefinitionKind::Function(function) => {
            let body_scope = index.node_scope(NodeWithScopeRef::Function(function.node(&module)));
            index
                .class_definition_of_method(db, body_scope)
                .and_then(|class| class.name(db))
        }
        _ => None,
    };
    match class_name {
        Some(class_name) => format!("{class_name}.{name}"),
        None => name,
    }
}

/// Formats parameter names for a diagnostic message: "`a`", "`a` and `b`", "`a`, `b`, and `c`".
fn format_names(names: &[Name]) -> String {
    match names {
        [] => String::new(),
        [name] => format!("parameter `{name}`"),
        [first, second] => format!("parameters `{first}` and `{second}`"),
        [rest @ .., last] => {
            let rest = rest
                .iter()
                .map(|name| format!("`{name}`"))
                .collect::<Vec<_>>()
                .join(", ");
            format!("parameters {rest}, and `{last}`")
        }
    }
}
