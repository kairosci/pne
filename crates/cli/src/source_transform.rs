use std::path::Path;

use oxc::allocator::Allocator;
use oxc::codegen::Codegen;
use oxc::diagnostics::OxcDiagnostic;
use oxc::parser::Parser;
use oxc::semantic::SemanticBuilder;
use oxc::span::SourceType;
use oxc::transformer::{JsxOptions, JsxRuntime, TransformOptions, Transformer};

pub(super) fn should_transform(path: &Path) -> bool {
    matches!(
        path.extension().and_then(std::ffi::OsStr::to_str),
        Some("ts" | "tsx" | "mts" | "cts" | "jsx")
    )
}

pub(super) fn transform(path: &Path, source: &str, is_module: bool) -> Result<String, String> {
    let source_type = SourceType::from_path(path)
        .map_err(|error| error.to_string())?
        .with_module(is_module)
        .with_commonjs(!is_module);
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, source, source_type).parse();
    if !parsed.diagnostics.is_empty() {
        return Err(format_diagnostics(parsed.diagnostics, source));
    }

    let mut program = parsed.program;
    let semantic = SemanticBuilder::new().build(&program);
    if !semantic.diagnostics.is_empty() {
        return Err(format_diagnostics(semantic.diagnostics, source));
    }

    let scoping = semantic.semantic.into_scoping();
    let options = TransformOptions {
        jsx: JsxOptions {
            runtime: JsxRuntime::Classic,
            ..JsxOptions::default()
        },
        ..TransformOptions::default()
    };
    let transformed =
        Transformer::new(&allocator, path, &options).build_with_scoping(scoping, &mut program);
    if !transformed.diagnostics.is_empty() {
        return Err(format_diagnostics(transformed.diagnostics, source));
    }

    Ok(Codegen::new().build(&program).code)
}

fn format_diagnostics(
    diagnostics: impl IntoIterator<Item = OxcDiagnostic>,
    source: &str,
) -> String {
    diagnostics
        .into_iter()
        .map(|diagnostic| diagnostic.render_with_source_code(source.to_owned()))
        .collect::<Vec<_>>()
        .join("\n")
}
