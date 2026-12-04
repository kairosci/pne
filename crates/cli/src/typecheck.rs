use std::path::Path;
use std::sync::Arc;

use tsr_arena::Counters;
use tsr_bundled::BundledFs;
use tsr_compiler::{
    CompilerConfigHost,
    diagnostic_writer::{DiagnosticWriter, FormattingOptions},
};
use tsr_core::{CompilerOptions, JsxEmit, Tristate};
use tsr_embed::{FileCache, Program, ProgramOptions, Session};
use tsr_jsstring::JsString;
use tsr_vfs::FileSystem;

pub(super) struct TypeCheckResult {
    pub(super) diagnostics: String,
    pub(super) has_errors: bool,
}

pub(super) fn check_file(path: &Path) -> Result<TypeCheckResult, String> {
    if !is_typescript_file(path) {
        return Err("type checking accepts .ts, .tsx, .mts, and .cts files".to_owned());
    }

    let path = std::fs::canonicalize(path).map_err(|error| error.to_string())?;
    let host: Arc<dyn FileSystem> = Arc::new(BundledFs::new(tsr_vfs::os::shared_fs()));
    let (config, current_directory) = load_project_config(&path, host.clone())?;

    let options = ProgramOptions {
        config,
        host,
        current_directory: JsString::from_bytes(current_directory.as_bytes()),
        default_library_path: JsString::from_bytes(tsr_bundled::LIB_PATH),
        skip_module_resolution: false,
        single_threaded: Tristate::TRUE,
    };

    let mut cache = FileCache::new();
    let counters = Counters::new();
    let program = Program::load_live(options, &mut cache, &counters)
        .map_err(|error| format!("loading program: {error}"))?;
    let session = Session::from_program(Arc::new(program), &counters);
    let program = session.program();
    let mut diagnostics = program
        .program_diagnostics()
        .map_err(|error| format!("program diagnostics: {error}"))?
        .to_vec();
    diagnostics.extend(program.config_file_parsing_diagnostics());
    diagnostics.extend(
        program
            .syntactic_diagnostics(None)
            .map_err(|error| format!("syntax diagnostics: {error}"))?,
    );

    let mut operation = session
        .operation()
        .map_err(|error| format!("initializing checker: {error}"))?;
    for file in program.files() {
        diagnostics.extend(
            program
                .semantic_diagnostics_with_checker(&mut operation, file)
                .map_err(|error| format!("semantic diagnostics: {error}"))?,
        );
    }

    let diagnostics = program
        .sort_and_deduplicate_diagnostics(&diagnostics)
        .map_err(|error| format!("sorting diagnostics: {error}"))?;
    let has_errors = diagnostics
        .iter()
        .any(|diagnostic| diagnostic.category == 1);
    let mut writer = DiagnosticWriter::new(
        program,
        FormattingOptions {
            current_directory: current_directory.as_bytes().to_vec(),
            case_sensitive: program.use_case_sensitive_file_names(),
            ..FormattingOptions::default()
        },
    );
    let sorted = writer
        .sorted(&diagnostics)
        .map_err(|error| format!("sorting output: {error}"))?;
    let diagnostics = writer
        .format(&sorted, false)
        .map_err(|error| format!("formatting diagnostics: {error}"))?;

    Ok(TypeCheckResult {
        diagnostics: String::from_utf8_lossy(&diagnostics).into_owned(),
        has_errors,
    })
}

fn load_project_config(
    source_path: &Path,
    host: Arc<dyn FileSystem>,
) -> Result<(tsr_tsoptions::ParsedCommandLine, String), String> {
    let config_path = find_tsconfig(source_path);
    let Some(config_path) = config_path else {
        let current_directory = source_path
            .parent()
            .and_then(Path::to_str)
            .ok_or_else(|| "TypeScript directory is not valid UTF-8".to_owned())?;
        let root_file = source_path
            .to_str()
            .ok_or_else(|| "TypeScript path is not valid UTF-8".to_owned())?;
        let config = tsr_tsoptions::ParsedCommandLine::new(
            CompilerOptions {
                jsx: JsxEmit::PRESERVE,
                ..CompilerOptions::default()
            },
            vec![JsString::from_bytes(root_file.as_bytes())],
        );
        return Ok((config, current_directory.to_owned()));
    };

    let config_path = std::fs::canonicalize(config_path)
        .map_err(|error| format!("cannot resolve tsconfig.json: {error}"))?;
    let config_name = config_path
        .to_str()
        .ok_or_else(|| "tsconfig.json path is not valid UTF-8".to_owned())?;
    let current_directory = config_path
        .parent()
        .and_then(Path::to_str)
        .ok_or_else(|| "tsconfig.json directory is not valid UTF-8".to_owned())?;
    let config_host =
        CompilerConfigHost::new_live(host, JsString::from_bytes(current_directory.as_bytes()));
    let parsed = tsr_tsoptions::get_parsed_command_line_of_config_file(
        config_name.as_bytes(),
        &CompilerOptions::default(),
        &tsr_tsoptions::ConfigValue::Null,
        &config_host,
    )
    .map_err(|error| format!("cannot parse tsconfig.json: {error}"))?;
    let mut config = parsed
        .command_line
        .ok_or_else(|| "cannot read tsconfig.json".to_owned())?;

    if config.options.jsx == JsxEmit::NONE {
        config.options.jsx = JsxEmit::PRESERVE;
    }

    Ok((config, current_directory.to_owned()))
}

fn find_tsconfig(source_path: &Path) -> Option<std::path::PathBuf> {
    let mut directory = source_path.parent()?;
    loop {
        let candidate = directory.join("tsconfig.json");
        if candidate.is_file() {
            return Some(candidate);
        }
        directory = directory.parent()?;
    }
}

fn is_typescript_file(path: &Path) -> bool {
    matches!(
        path.extension().and_then(std::ffi::OsStr::to_str),
        Some("ts" | "tsx" | "mts" | "cts")
    )
}
