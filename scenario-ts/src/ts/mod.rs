//! TypeScript source compilation and QuickJS scenario driver.
mod runtime;
pub use runtime::{TsRun, run_compiled_with_runner, run_ts, run_ts_with_runner};

use oxc::allocator::Allocator;
use oxc::ast::ast::{
    Declaration, Decorator, ImportExpression, ImportOrExportKind, JSXElement, JSXFragment,
    Statement, TSEnumDeclaration, TSModuleDeclaration, TSModuleDeclarationBody,
};
use oxc::ast_visit::Visit;
use oxc::codegen::{Codegen, CodegenOptions};
use oxc::parser::Parser;
use oxc::semantic::SemanticBuilder;
use oxc::span::{GetSpan, SourceType, Span};
use oxc::transformer::{TransformOptions, Transformer};
use std::path::Path;

#[derive(Debug, Clone, serde::Serialize)]
pub struct CompileDiagnostic {
    pub message: String,
    pub line: u32,
    pub column: u32,
}
#[derive(Debug, Clone, serde::Serialize)]
pub struct CompileError {
    pub diagnostics: Vec<CompileDiagnostic>,
}
impl std::fmt::Display for CompileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for d in &self.diagnostics {
            writeln!(f, "{}:{}: {}", d.line, d.column, d.message)?;
        }
        Ok(())
    }
}
impl std::error::Error for CompileError {}

#[derive(Debug)]
pub struct CompiledScript {
    pub components: Vec<String>,
    pub components_position: Option<(u32, u32)>,
    pub js: String,
    pub sourcemap: oxc_sourcemap::SourceMap,
    pub(crate) lookup: Vec<Vec<oxc_sourcemap::Token>>,
    pub file_name: String,
    pub(crate) rewrite_line: u32,
    pub(crate) rewrite_column: u32,
    pub(crate) rewrite_delta: u32,
}

fn location(source: &str, offset: usize) -> (u32, u32) {
    let prefix = source.get(..offset.min(source.len())).unwrap_or("");
    (
        prefix.bytes().filter(|b| *b == b'\n').count() as u32 + 1,
        prefix.rsplit('\n').next().unwrap_or("").chars().count() as u32 + 1,
    )
}
fn diagnostic(source: &str, message: impl Into<String>, span: Span) -> CompileDiagnostic {
    let (line, column) = location(source, span.start as usize);
    CompileDiagnostic {
        message: message.into(),
        line,
        column,
    }
}
fn oxc_diagnostics(
    source: &str,
    errors: Vec<oxc::diagnostics::OxcDiagnostic>,
) -> Vec<CompileDiagnostic> {
    errors
        .into_iter()
        .map(|d| {
            let offset = d
                .labels
                .as_ref()
                .and_then(|ls| ls.first())
                .map_or(0, |l| l.offset());
            let (line, column) = location(source, offset);
            CompileDiagnostic {
                message: d.message.to_string(),
                line,
                column,
            }
        })
        .collect()
}
#[derive(Default)]
struct Forbidden(Vec<(&'static str, Span)>);
fn type_only_namespace(it: &TSModuleDeclaration<'_>) -> bool {
    if it.declare {
        return true;
    }
    match &it.body {
        Some(TSModuleDeclarationBody::TSModuleDeclaration(nested)) => type_only_namespace(nested),
        Some(TSModuleDeclarationBody::TSModuleBlock(block)) => {
            block.body.iter().all(|stmt| match stmt {
                Statement::TSInterfaceDeclaration(_) | Statement::TSTypeAliasDeclaration(_) => true,
                Statement::ExportNamedDeclaration(export) => {
                    export.export_kind == ImportOrExportKind::Type
                        || matches!(
                            export.declaration,
                            Some(
                                Declaration::TSInterfaceDeclaration(_)
                                    | Declaration::TSTypeAliasDeclaration(_)
                            )
                        )
                }
                Statement::TSModuleDeclaration(nested) => type_only_namespace(nested),
                _ => false,
            })
        }
        None => true,
    }
}
impl<'a> Visit<'a> for Forbidden {
    fn visit_ts_enum_declaration(&mut self, it: &TSEnumDeclaration<'a>) {
        self.0.push(("enum is unsupported", it.span()));
    }
    fn visit_ts_module_declaration(&mut self, it: &TSModuleDeclaration<'a>) {
        if !type_only_namespace(it) {
            self.0.push(("value namespace is unsupported", it.span()));
        }
    }
    fn visit_decorator(&mut self, it: &Decorator<'a>) {
        self.0.push(("decorators are unsupported", it.span()));
    }
    fn visit_jsx_element(&mut self, it: &JSXElement<'a>) {
        self.0.push(("JSX is unsupported", it.span()));
    }
    fn visit_jsx_fragment(&mut self, it: &JSXFragment<'a>) {
        self.0.push(("JSX is unsupported", it.span()));
    }
    fn visit_import_expression(&mut self, it: &ImportExpression<'a>) {
        self.0.push(("dynamic imports are unsupported", it.span()));
    }
}

fn component_literals(declaration: &Declaration<'_>) -> Option<Vec<String>> {
    use oxc::ast::ast::{ArrayExpressionElement, Expression, VariableDeclarationKind};
    let Declaration::VariableDeclaration(var) = declaration else {
        return None;
    };
    let [item] = var.declarations.as_slice() else {
        return None;
    };
    if var.kind != VariableDeclarationKind::Const
        || var.declare
        || item.id.get_binding_identifier()?.name != "components"
    {
        return None;
    }
    let mut expr = item.init.as_ref()?;
    loop {
        expr = match expr {
            Expression::TSSatisfiesExpression(e) => &e.expression,
            Expression::TSAsExpression(e) if e.type_annotation.is_const_type_reference() => {
                &e.expression
            }
            Expression::ParenthesizedExpression(e) => &e.expression,
            _ => break,
        };
    }
    let Expression::ArrayExpression(array) = expr else {
        return None;
    };
    array
        .elements
        .iter()
        .map(|element| match element {
            ArrayExpressionElement::StringLiteral(s) => Some(s.value.to_string()),
            ArrayExpressionElement::TemplateLiteral(t) if t.expressions.is_empty() => {
                Some(t.quasis.first()?.value.cooked.as_ref()?.to_string())
            }
            _ => None,
        })
        .collect()
}

pub fn compile(ts_source: &str, file_name: &str) -> Result<CompiledScript, CompileError> {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, ts_source, SourceType::ts()).parse();
    if !parsed.errors.is_empty() {
        return Err(CompileError {
            diagnostics: oxc_diagnostics(ts_source, parsed.errors),
        });
    }
    let mut program = parsed.program;
    let mut forbidden = Forbidden::default();
    forbidden.visit_program(&program);
    if !forbidden.0.is_empty() {
        return Err(CompileError {
            diagnostics: forbidden
                .0
                .into_iter()
                .map(|(m, s)| diagnostic(ts_source, m, s))
                .collect(),
        });
    }
    let mut components = Vec::new();
    let mut components_position = None;
    for stmt in &mut program.body {
        if let Statement::ExportNamedDeclaration(export) = stmt {
            let Some(values) = export
                .declaration
                .as_ref()
                .and_then(component_literals)
                .filter(|_| components_position.is_none())
            else {
                return Err(CompileError {
                    diagnostics: vec![diagnostic(
                        ts_source,
                        "runtime import/export is unsupported except for one export const components initialized with an array literal of string literals",
                        export.span,
                    )],
                });
            };
            components = values;
            components_position = Some(location(ts_source, export.span.start as usize));
            *stmt = Statement::from(export.declaration.take().unwrap());
        }
    }
    let semantic = SemanticBuilder::new().build(&program);
    if !semantic.errors.is_empty() {
        return Err(CompileError {
            diagnostics: oxc_diagnostics(ts_source, semantic.errors),
        });
    }
    let options = TransformOptions::default();
    let transformed = Transformer::new(&allocator, Path::new(file_name), &options)
        .build_with_scoping(semantic.semantic.into_scoping(), &mut program);
    if !transformed.errors.is_empty() {
        return Err(CompileError {
            diagnostics: oxc_diagnostics(ts_source, transformed.errors),
        });
    }
    use oxc::ast::ast::Statement;
    let mut defaults = 0;
    let mut diagnostics = vec![];
    for stmt in &program.body {
        match stmt {
            Statement::ExportDefaultDeclaration(_) => defaults += 1,
            Statement::ImportDeclaration(_)
            | Statement::ExportNamedDeclaration(_)
            | Statement::ExportAllDeclaration(_)
            | Statement::TSExportAssignment(_)
            | Statement::TSNamespaceExportDeclaration(_) => diagnostics.push(diagnostic(
                ts_source,
                "runtime import/export is unsupported",
                stmt.span(),
            )),
            _ => {}
        }
    }
    if defaults != 1 {
        diagnostics.push(CompileDiagnostic {
            message: "expected exactly one default export".into(),
            line: 1,
            column: 1,
        });
    }
    if !diagnostics.is_empty() {
        return Err(CompileError { diagnostics });
    }
    let printed = Codegen::new()
        .with_options(CodegenOptions {
            source_map_path: Some(file_name.into()),
            ..Default::default()
        })
        .build(&program);
    let marker = "export default ";
    let emitted = Parser::new(&allocator, &printed.code, SourceType::mjs()).parse();
    let pos = emitted
        .program
        .body
        .iter()
        .find_map(|statement| {
            if let Statement::ExportDefaultDeclaration(declaration) = statement {
                Some(declaration.span.start as usize)
            } else {
                None
            }
        })
        .expect("validated default export is emitted");
    assert!(printed.code[pos..].starts_with(marker));
    let (rewrite_line, rewrite_column) = location(&printed.code, pos);
    let rewrite_delta = "globalThis.__scenario_main = ".len() as u32 - marker.len() as u32;
    let mut js = printed.code;
    js.replace_range(pos..pos + marker.len(), "globalThis.__scenario_main = ");
    let sourcemap = printed.map.expect("source map enabled");
    let lookup = sourcemap
        .generate_lookup_table()
        .into_iter()
        .map(<[_]>::to_vec)
        .collect();
    Ok(CompiledScript {
        components,
        components_position,
        js,
        sourcemap,
        lookup,
        file_name: file_name.into(),
        rewrite_line,
        rewrite_column,
        rewrite_delta,
    })
}
