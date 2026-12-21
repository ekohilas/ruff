//! The code action that fixes a `keyword-only-function` definition together with its calls.
//!
//! The fix attached to a `keyword-only-function` diagnostic on a definition only edits the
//! definition, so applying it on its own breaks every call that still passes arguments
//! positionally. This code action also rewrites the calls that find-references locates across the
//! project, so that the program keeps working once the action is applied.

use ruff_db::files::File;
use ruff_db::parsed::parsed_module;
use ruff_diagnostics::Edit;
use ruff_python_ast::find_node::covering_node;
use ruff_python_ast::{self as ast, AnyNodeRef};
use ruff_text_size::{Ranged, TextRange};
use rustc_hash::FxHashMap;
use ty_project::Db;
use ty_python_core::ProgramFile;
use ty_python_core::definition::Definition;
use ty_python_semantic::{keyword_only_call_edits, keyword_only_definition_fix};

use crate::QuickFix;
use crate::find_references::find_references;

/// Returns the code action that makes a function's parameters keyword-only and rewrites the
/// project's calls to it, given the range of a `keyword-only-function` diagnostic.
///
/// Returns `None` if the diagnostic is not on a function definition, or if the definition can't
/// be fixed automatically.
pub(crate) fn keyword_only_fix_with_calls(
    db: &dyn Db,
    file: ProgramFile<'_>,
    diagnostic_range: TextRange,
) -> Option<QuickFix> {
    let parsed = parsed_module(db, file.python_file(db)).load(db);
    // The diagnostic covers the function's name, so the covering node is the name's identifier.
    let covering = covering_node(parsed.syntax().into(), diagnostic_range);
    let Some(AnyNodeRef::StmtFunctionDef(function)) = covering
        .ancestors()
        .find(|node| !matches!(node, AnyNodeRef::Identifier(_)))
    else {
        return None;
    };
    if function.name.range() != diagnostic_range {
        return None;
    }

    let definition_fix = keyword_only_definition_fix(db, file, function)?;

    // Calls to a class run its `__init__`, so look for references to the class instead.
    let reference_offset = if function.name.as_str() == "__init__" {
        enclosing_class_name_offset(&parsed, function)?
    } else {
        function.name.start()
    };

    let mut edits_by_file: FxHashMap<File, Vec<Edit>> = FxHashMap::default();
    for reference in find_references(db, file, reference_offset, false).unwrap_or_default() {
        if let Some(edits) = call_edits_at(
            db,
            reference.file(),
            reference.range(),
            definition_fix.definition,
        ) {
            edits_by_file
                .entry(reference.file())
                .or_default()
                .extend(edits);
        }
    }

    let current_file = file.file(db);
    let mut edits = definition_fix.edits;
    edits.extend(edits_by_file.remove(&current_file).unwrap_or_default());

    let mut edits_in_other_files: Vec<_> = edits_by_file.into_iter().collect();
    edits_in_other_files.sort_by_key(|(file, _)| file.path(db).as_str().to_string());

    Some(QuickFix {
        title: "Make the parameters keyword-only and update all calls".to_string(),
        edits,
        edits_in_other_files,
        preferred: true,
    })
}

/// Returns the edits for the call whose callee is the reference at `range` in `file`, if that call
/// invokes `function`.
///
/// For example, `f` in `f(1)` and `method` in `obj.method(1)` are callee references.
fn call_edits_at(
    db: &dyn Db,
    file: File,
    range: TextRange,
    function: Definition<'_>,
) -> Option<Vec<Edit>> {
    let program_file = db.program_file(file);
    let parsed = parsed_module(db, program_file.python_file(db)).load(db);
    let covering = covering_node(parsed.syntax().into(), range);
    // For `obj.method`, the covering node is the identifier `method` inside the attribute
    // expression.
    let mut ancestors = covering
        .ancestors()
        .filter(|node| !matches!(node, AnyNodeRef::Identifier(_)));
    let callee = ancestors.next()?;
    let AnyNodeRef::ExprCall(call) = ancestors.next()? else {
        return None;
    };
    if call.func.range() != callee.range() {
        return None;
    }
    keyword_only_call_edits(db, program_file, call, function)
}

/// Returns the start of the name of the class whose body defines `method`.
fn enclosing_class_name_offset(
    parsed: &ruff_db::parsed::ParsedModuleRef,
    method: &ast::StmtFunctionDef,
) -> Option<ruff_text_size::TextSize> {
    let covering = covering_node(parsed.syntax().into(), method.range());
    covering
        .ancestors()
        .skip(1)
        .find_map(|node| match node {
            AnyNodeRef::StmtClassDef(class) => Some(class),
            _ => None,
        })
        .filter(|class| class.body.iter().any(|stmt| stmt.range() == method.range()))
        .map(|class| class.name.start())
}
