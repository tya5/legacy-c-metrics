//! Test-only input boundary until there is an internal production caller.
//! No filesystem, driver, wire types, or CLI options belong in this stage.

#[derive(Debug)]
pub(super) struct CompileEntry<'a, 'args> {
    pub(super) directory: &'a str,
    pub(super) file: &'a str,
    pub(super) arguments: &'args [&'a str],
}

/// An invocation in the supported GNU C17 subset, not a resolved profile.
/// Both source spellings must be checked against the same real main by the
/// caller. In particular this type confers no permission to open a path.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct CompilePlan<'a> {
    pub(super) directory: &'a str,
    pub(super) entry_file: &'a str,
    pub(super) argv_input: &'a str,
    pub(super) target: &'a str,
    pub(super) include_roots: Vec<&'a str>,
    pub(super) macros: Vec<MacroOp<'a>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum MacroOp<'a> {
    Define { name: &'a str, value: &'a str },
    Undef(&'a str),
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum NormalizeError<'a> {
    /// Bad entry syntax, operand shape, or ambiguous singleton option.
    Invalid {
        argument: Option<usize>,
        reason: &'static str,
    },
    /// A recognizable request outside the supported analysis mode. The
    /// caller can preserve independent S/P without running this profile.
    Unsupported {
        argument: Option<usize>,
        value: &'a str,
        reason: &'static str,
    },
}

fn invalid(argument: impl Into<Option<usize>>, reason: &'static str) -> NormalizeError<'static> {
    NormalizeError::Invalid {
        argument: argument.into(),
        reason,
    }
}

fn unsupported<'a>(argument: usize, value: &'a str, reason: &'static str) -> NormalizeError<'a> {
    NormalizeError::Unsupported {
        argument: Some(argument),
        value,
        reason,
    }
}

fn nonempty_scalar(value: &str) -> bool {
    !value.trim().is_empty() && !value.contains(['\0', '\r', '\n'])
}

// Reject UNC and explicit device namespaces (including slash variants),
// without interpreting or opening any path on the current host.
fn network_or_device(value: &str) -> bool {
    matches!(value.as_bytes(), [b'/' | b'\\', b'/' | b'\\', ..])
}

fn drive_absolute(value: &str) -> bool {
    matches!(value.as_bytes(), [drive, b':', b'/' | b'\\', ..] if drive.is_ascii_alphabetic())
}

fn driver_basename(value: &str) -> &str {
    // Use Windows separators only for an explicitly drive-absolute path.
    // In particular, a POSIX executable basename can contain a literal '\'.
    if drive_absolute(value) {
        value.rsplit(['/', '\\']).next().unwrap_or(value)
    } else {
        value
            .rsplit_once('/')
            .map_or(value, |(_, basename)| basename)
    }
}

// Recognize absolute syntax independent of the test host. Path resolution,
// aliases, containment and platform-specific validity are later work.
fn absolute_directory(value: &str) -> bool {
    if !nonempty_scalar(value) || network_or_device(value) {
        return false;
    }
    value.starts_with('/') || drive_absolute(value)
}

fn path_operand(value: &str) -> bool {
    nonempty_scalar(value) && !value.starts_with(['-', '@']) && !network_or_device(value)
}

fn macro_name(value: &str) -> bool {
    let mut bytes = value.bytes();
    bytes
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == b'_')
        && bytes.all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

// Classify only the GNU C17 function parameter list here. No macro
// replacement parsing or object-like fallback for these declarations.
fn function_macro_name(value: &str) -> bool {
    let Some((name, params)) = value.split_once('(') else {
        return false;
    };
    let Some(params) = params.strip_suffix(')') else {
        return false;
    };
    if !macro_name(name) {
        return false;
    }
    if params.trim_ascii().is_empty() {
        return true;
    }
    let mut names = std::collections::HashSet::new();
    let mut parameters = params.split(',').peekable();
    while let Some(raw) = parameters.next() {
        let parameter = raw.trim_ascii();
        if parameter == "..." {
            return parameters.peek().is_none();
        }
        let named_variadic = parameter.strip_suffix("...");
        let name = named_variadic.map_or(parameter, str::trim_ascii_end);
        if !macro_name(name) || name == "__VA_ARGS__" || !names.insert(name) {
            return false;
        }
        if named_variadic.is_some() {
            return parameters.peek().is_none();
        }
    }
    true
}

fn target_word(value: &str) -> bool {
    value.split('-').all(|part| {
        part.bytes()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric())
            && part
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.'))
    })
}

fn option_operand<'a>(
    args: &[&'a str],
    cursor: &mut usize,
    attached: &'a str,
) -> Result<(usize, &'a str), NormalizeError<'a>> {
    let at = *cursor;
    if attached.is_empty() {
        *cursor += 1;
        args.get(*cursor)
            .copied()
            .filter(|value| path_operand(value))
            .map(|value| (*cursor, value))
            .ok_or_else(|| invalid(at, "missing or malformed option operand"))
    } else {
        Ok((at, attached))
    }
}

fn singleton(seen: &mut bool, at: usize) -> Result<(), NormalizeError<'static>> {
    if std::mem::replace(seen, true) {
        Err(invalid(at, "repeated singleton option"))
    } else {
        Ok(())
    }
}

pub(super) fn normalize<'a>(
    entry: CompileEntry<'a, '_>,
) -> Result<CompilePlan<'a>, NormalizeError<'a>> {
    if !absolute_directory(entry.directory) {
        return Err(invalid(None, "directory must be an explicit absolute path"));
    }
    if !path_operand(entry.file) {
        return Err(invalid(None, "missing or malformed entry file"));
    }
    let args = entry.arguments;
    let Some(&driver) = args.first() else {
        return Err(invalid(None, "arguments must contain argv[0]"));
    };
    for (at, arg) in args.iter().enumerate() {
        if !nonempty_scalar(arg) {
            return Err(invalid(at, "empty or multiline argument"));
        }
    }
    if !path_operand(driver) || !matches!(driver_basename(driver), "clang" | "clang.exe") {
        return Err(unsupported(0, driver, "expected Clang GNU driver spelling"));
    }

    let (mut standard, mut language, mut compile_only, mut output) = (false, false, false, false);
    let (mut target, mut input) = (None, None);
    let (mut include_roots, mut macros) = (Vec::new(), Vec::new());
    let mut at = 1;
    while let Some(&arg) = args.get(at) {
        if let Some(value) = arg.strip_prefix("-std=") {
            singleton(&mut standard, at)?;
            if value.is_empty() {
                return Err(invalid(at, "missing language standard"));
            }
            if value != "gnu17" {
                return Err(unsupported(at, value, "only gnu17 is implemented"));
            }
        } else if let Some(value) = arg.strip_prefix("--target=") {
            if !target_word(value) {
                return Err(invalid(at, "malformed target spelling"));
            }
            if target.replace(value).is_some() {
                return Err(invalid(at, "repeated target"));
            }
        } else if arg == "-x" {
            if input.is_some() {
                return Err(invalid(at, "-x must precede the source operand"));
            }
            singleton(&mut language, at)?;
            let (value_at, value) = option_operand(args, &mut at, "")?;
            if value != "c" {
                return Err(unsupported(value_at, value, "only C is implemented"));
            }
        } else if arg == "-c" {
            singleton(&mut compile_only, at)?;
        } else if arg == "-o" {
            singleton(&mut output, at)?;
            let _unused = option_operand(args, &mut at, "")?;
        } else if arg == "-I-" {
            return Err(unsupported(
                at,
                arg,
                "include search separator is not accepted",
            ));
        } else if let Some(path) = arg.strip_prefix("-I") {
            let (value_at, value) = option_operand(args, &mut at, path)?;
            if !path_operand(value) {
                return Err(invalid(value_at, "malformed include root"));
            }
            if value.starts_with(['=', '$']) {
                return Err(unsupported(
                    value_at,
                    value,
                    "special include root spelling is not accepted",
                ));
            }
            include_roots.push(value);
        } else if let Some(raw) = arg.strip_prefix("-D") {
            let (value_at, operand) = option_operand(args, &mut at, raw)?;
            let (name, value) = operand.split_once('=').unwrap_or((operand, "1"));
            if value.trim_end().ends_with('\\') {
                return Err(invalid(value_at, "macro replacement ends with a backslash"));
            }
            if function_macro_name(name) {
                return Err(unsupported(
                    value_at,
                    operand,
                    "only object-like definitions are accepted",
                ));
            }
            if !macro_name(name) {
                return Err(invalid(value_at, "malformed macro definition"));
            }
            macros.push(MacroOp::Define { name, value });
        } else if let Some(raw) = arg.strip_prefix("-U") {
            let (value_at, name) = option_operand(args, &mut at, raw)?;
            if !macro_name(name) {
                return Err(invalid(value_at, "malformed macro name"));
            }
            macros.push(MacroOp::Undef(name));
        } else if arg.starts_with('@') {
            return Err(unsupported(at, arg, "response files are not accepted"));
        } else if arg == "-" {
            return Err(unsupported(at, arg, "standard input is not a source file"));
        } else if arg.starts_with('-') {
            return Err(unsupported(
                at,
                arg,
                "option outside the normalization subset",
            ));
        } else if !path_operand(arg) {
            return Err(invalid(at, "malformed source operand"));
        } else if input.replace((at, arg)).is_some() {
            return Err(invalid(at, "more than one source operand"));
        }
        at += 1;
    }
    let (input_at, argv_input) = input.ok_or_else(|| invalid(None, "missing source operand"))?;
    if !standard {
        return Err(invalid(None, "explicit -std=gnu17 is required"));
    }
    let target = target.ok_or_else(|| invalid(None, "explicit --target is required"))?;
    if !language {
        if !argv_input.ends_with(".c") {
            return Err(unsupported(
                input_at,
                argv_input,
                "expected a .c input without -x c",
            ));
        }
        if !entry.file.ends_with(".c") {
            return Err(NormalizeError::Unsupported {
                argument: None,
                value: entry.file,
                reason: "expected a .c entry file without -x c",
            });
        }
    }
    Ok(CompilePlan {
        directory: entry.directory,
        entry_file: entry.file,
        argv_input,
        target,
        include_roots,
        macros,
    })
}
