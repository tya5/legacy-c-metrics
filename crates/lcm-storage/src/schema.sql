-- The one schema of a `--db` file (ADR-017). There are no migrations before 1.0
-- (ADR-081): a change edits this file and raises SCHEMA_VERSION in lib.rs.

CREATE TABLE snapshot (
    id INTEGER PRIMARY KEY,
    snapshot_schema_version INTEGER NOT NULL,
    lcm_version TEXT NOT NULL,
    engine_abi_version INTEGER NOT NULL,
    clang_version TEXT NOT NULL,
    created_at_utc TEXT NOT NULL,
    -- ADR-023: the configuration file; NULL when none was used.
    config_path TEXT,
    config_sha256 TEXT,
    excluded_file_count INTEGER NOT NULL
);

CREATE TABLE build_profile (
    snapshot_id INTEGER NOT NULL REFERENCES snapshot(id),
    build_profile_id TEXT NOT NULL,
    compile_commands TEXT NOT NULL,
    entry_count INTEGER NOT NULL,
    PRIMARY KEY (snapshot_id, build_profile_id)
);

-- ADR-074, ADR-076, ADR-077: the external evidence's inputs. `standard`, `run` and
-- `other_kinds` are of a SARIF input.
CREATE TABLE evidence_input (
    snapshot_id INTEGER NOT NULL REFERENCES snapshot(id),
    id INTEGER NOT NULL,
    kind TEXT NOT NULL,
    build_profile_id TEXT NOT NULL,
    path TEXT NOT NULL,
    sha256 TEXT NOT NULL,
    tool TEXT,
    tool_version TEXT,
    standard TEXT,
    run INTEGER,
    other_kinds INTEGER,
    unmatched INTEGER NOT NULL,
    PRIMARY KEY (snapshot_id, id)
);

-- ADR-079: the linked ELF files and their sections that occupy memory, in file order.
CREATE TABLE artifact (
    id INTEGER PRIMARY KEY,
    snapshot_id INTEGER NOT NULL REFERENCES snapshot(id),
    build_profile_id TEXT NOT NULL,
    path TEXT NOT NULL,
    evidence_input INTEGER NOT NULL,
    UNIQUE (snapshot_id, build_profile_id, path)
);
CREATE TABLE artifact_section (
    artifact_id INTEGER NOT NULL REFERENCES artifact(id),
    ordinal INTEGER NOT NULL,
    name TEXT NOT NULL,
    size INTEGER NOT NULL,
    class TEXT NOT NULL,
    PRIMARY KEY (artifact_id, ordinal)
);

-- `ordinal` is the input order: files are written as they arrive and read back in it
-- (ADR-015).
CREATE TABLE source_file (
    id INTEGER PRIMARY KEY,
    snapshot_id INTEGER NOT NULL REFERENCES snapshot(id),
    ordinal INTEGER NOT NULL,
    path TEXT NOT NULL,
    input_hash TEXT NOT NULL,
    analysis_status TEXT NOT NULL,
    UNIQUE (snapshot_id, path),
    UNIQUE (snapshot_id, ordinal)
);

-- `translation_units` (ADR-024): the units that read a header, a JSON array of
-- root-relative paths; NULL for a unit's own record.
CREATE TABLE file_profile (
    source_file_id INTEGER NOT NULL REFERENCES source_file(id),
    build_profile_id TEXT NOT NULL,
    analysis_status TEXT NOT NULL,
    command_hash TEXT,
    dependency_hash TEXT,
    translation_units TEXT,
    PRIMARY KEY (source_file_id, build_profile_id)
);

-- `name` is NULL for a function whose arms name it differently (ADR-025 R3); those
-- names are `arm_names`, a JSON array (Issue #71). `effective_name` is Clang's (ADR-022).
CREATE TABLE function_record (
    id INTEGER PRIMARY KEY,
    source_file_id INTEGER NOT NULL REFERENCES source_file(id),
    ordinal INTEGER NOT NULL,
    function_id TEXT NOT NULL,
    name TEXT,
    arm_names TEXT,
    effective_name TEXT,
    origin TEXT NOT NULL,
    start_line INTEGER NOT NULL,
    start_column INTEGER NOT NULL,
    end_line INTEGER NOT NULL,
    end_column INTEGER NOT NULL,
    written_sha256 TEXT,
    UNIQUE (source_file_id, ordinal),
    UNIQUE (source_file_id, function_id)
);

-- ADR-119: the fingerprint of a function's preprocessed tokens in each profile that
-- compiles it; NULL with the reason where it is not available. No row: not compiled.
CREATE TABLE function_compiled (
    function_record_id INTEGER NOT NULL REFERENCES function_record(id),
    ordinal INTEGER NOT NULL,
    build_profile_id TEXT NOT NULL,
    compiled_sha256 TEXT,
    unavailable_reason TEXT,
    PRIMARY KEY (function_record_id, ordinal),
    UNIQUE (function_record_id, build_profile_id),
    CHECK ((compiled_sha256 IS NULL) = (unavailable_reason IS NOT NULL))
) WITHOUT ROWID;

-- ADR-119: the declarations and directives written outside the functions, in order.
CREATE TABLE outside_text (
    source_file_id INTEGER NOT NULL REFERENCES source_file(id),
    ordinal INTEGER NOT NULL,
    start_line INTEGER NOT NULL,
    end_line INTEGER NOT NULL,
    sha256 TEXT NOT NULL,
    PRIMARY KEY (source_file_id, ordinal)
) WITHOUT ROWID;

-- ADR-026.
CREATE TABLE macro_definition (
    id INTEGER PRIMARY KEY,
    source_file_id INTEGER NOT NULL REFERENCES source_file(id),
    ordinal INTEGER NOT NULL,
    macro_id TEXT NOT NULL,
    name TEXT NOT NULL,
    kind TEXT NOT NULL,
    start_line INTEGER NOT NULL,
    start_column INTEGER NOT NULL,
    end_line INTEGER NOT NULL,
    end_column INTEGER NOT NULL,
    UNIQUE (source_file_id, ordinal),
    UNIQUE (source_file_id, macro_id)
);

-- ADR-054.
-- `aliases` is a JSON array of names, NULL when they cannot be told (ADR-082).
CREATE TABLE record_definition (
    id INTEGER PRIMARY KEY,
    source_file_id INTEGER NOT NULL REFERENCES source_file(id),
    ordinal INTEGER NOT NULL,
    record_id TEXT NOT NULL,
    name TEXT,
    aliases TEXT,
    kind TEXT NOT NULL,
    start_line INTEGER NOT NULL,
    start_column INTEGER NOT NULL,
    end_line INTEGER NOT NULL,
    end_column INTEGER NOT NULL,
    UNIQUE (source_file_id, ordinal),
    UNIQUE (source_file_id, record_id)
);

-- ADR-080: a record's layout in a profile. The numbers, (ADR-107) the byte order and
-- (ADR-112) `typedef_names`, a JSON array of names, are NULL, and there are no members,
-- where it is not available.
CREATE TABLE record_layout (
    id INTEGER PRIMARY KEY,
    record_definition_id INTEGER NOT NULL REFERENCES record_definition(id),
    build_profile_id TEXT NOT NULL,
    availability TEXT NOT NULL,
    unavailable_reason TEXT,
    size_bytes INTEGER,
    alignment_bytes INTEGER,
    byte_order TEXT,
    typedef_names TEXT,
    UNIQUE (record_definition_id, build_profile_id)
);

-- ADR-107: `dimensions` is a JSON array of the array lengths; NULL for no array.
CREATE TABLE record_layout_member (
    record_layout_id INTEGER NOT NULL REFERENCES record_layout(id),
    ordinal INTEGER NOT NULL,
    name TEXT,
    offset_bits INTEGER NOT NULL,
    size_bits INTEGER NOT NULL,
    bit_field INTEGER NOT NULL,
    kind TEXT NOT NULL,
    element_bits INTEGER NOT NULL,
    dimensions TEXT,
    spelling TEXT NOT NULL,
    target TEXT,
    PRIMARY KEY (record_layout_id, ordinal)
) WITHOUT ROWID;

-- ADR-107: an enum definition some profile read, and what each profile makes of it.
-- The size and the sign are NULL, and there are no constants, where it is not
-- available. A constant's value is decimal text: it can exceed an INTEGER.
CREATE TABLE enum_definition (
    id INTEGER PRIMARY KEY,
    source_file_id INTEGER NOT NULL REFERENCES source_file(id),
    ordinal INTEGER NOT NULL,
    enum_id TEXT NOT NULL,
    name TEXT,
    UNIQUE (source_file_id, ordinal),
    UNIQUE (source_file_id, enum_id)
);
CREATE TABLE enum_profile (
    id INTEGER PRIMARY KEY,
    enum_definition_id INTEGER NOT NULL REFERENCES enum_definition(id),
    build_profile_id TEXT NOT NULL,
    availability TEXT NOT NULL,
    unavailable_reason TEXT,
    size_bits INTEGER,
    signed INTEGER,
    UNIQUE (enum_definition_id, build_profile_id)
);
CREATE TABLE enum_constant (
    enum_profile_id INTEGER NOT NULL REFERENCES enum_profile(id),
    ordinal INTEGER NOT NULL,
    name TEXT NOT NULL,
    value TEXT NOT NULL,
    PRIMARY KEY (enum_profile_id, ordinal)
) WITHOUT ROWID;

-- ADR-085: a file-scope variable's definition, and what each profile that has it says;
-- NULL where the units that read the header differ.
CREATE TABLE variable_definition (
    id INTEGER PRIMARY KEY,
    source_file_id INTEGER NOT NULL REFERENCES source_file(id),
    ordinal INTEGER NOT NULL,
    variable_id TEXT NOT NULL,
    name TEXT NOT NULL,
    line INTEGER NOT NULL,
    column INTEGER NOT NULL,
    UNIQUE (source_file_id, ordinal),
    UNIQUE (source_file_id, name)
);
CREATE INDEX variable_definition_name ON variable_definition (name);
CREATE TABLE variable_profile (
    variable_definition_id INTEGER NOT NULL REFERENCES variable_definition(id),
    ordinal INTEGER NOT NULL,
    build_profile_id TEXT NOT NULL,
    internal_linkage INTEGER,
    const INTEGER,
    volatile INTEGER,
    kept INTEGER,
    macro TEXT,
    copied INTEGER,
    -- ADR-119; NULL where it is not available.
    compiled_sha256 TEXT,
    PRIMARY KEY (variable_definition_id, ordinal)
) WITHOUT ROWID;

-- A value belongs to the entity one of the references names, else to the file; a value
-- of an artifact (ADR-079) is of no source file.
-- `value` has no type: the NUMERIC affinity would turn 3.0 into 3. `evidence_inputs`
-- (ADR-074) is a JSON array of evidence_input ids; NULL when there are none.
CREATE TABLE metric_value (
    snapshot_id INTEGER NOT NULL REFERENCES snapshot(id),
    source_file_id INTEGER REFERENCES source_file(id),
    function_record_id INTEGER REFERENCES function_record(id),
    macro_definition_id INTEGER REFERENCES macro_definition(id),
    record_definition_id INTEGER REFERENCES record_definition(id),
    variable_definition_id INTEGER REFERENCES variable_definition(id),
    artifact_id INTEGER REFERENCES artifact(id),
    entity_kind TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    build_profile_id TEXT,
    metric_id TEXT NOT NULL,
    scope TEXT NOT NULL,
    value,
    numerator NUMERIC,
    denominator NUMERIC,
    formula_version TEXT NOT NULL,
    availability TEXT NOT NULL,
    unavailable_reason TEXT,
    estimated INTEGER NOT NULL,
    measured INTEGER NOT NULL,
    evidence_inputs TEXT
);
CREATE INDEX metric_value_owner ON metric_value (source_file_id);

CREATE TABLE diagnostic (
    snapshot_id INTEGER NOT NULL REFERENCES snapshot(id),
    -- NULL: the diagnostic is of no analyzed file (ADR-091, an unusable database entry).
    source_file_id INTEGER REFERENCES source_file(id),
    severity TEXT NOT NULL,
    code TEXT NOT NULL,
    message TEXT NOT NULL,
    path TEXT NOT NULL,
    build_profile_id TEXT,
    range_start_line INTEGER,
    range_start_column INTEGER,
    range_end_line INTEGER,
    range_end_column INTEGER,
    location_path TEXT,
    location_line INTEGER,
    location_column INTEGER
);
CREATE INDEX diagnostic_owner ON diagnostic (source_file_id);

-- ADR-035: the include graph's edges.
CREATE TABLE include_directive (
    id INTEGER PRIMARY KEY,
    source_file_id INTEGER NOT NULL REFERENCES source_file(id),
    build_profile_id TEXT NOT NULL,
    line INTEGER NOT NULL,
    column INTEGER NOT NULL,
    target TEXT NOT NULL,
    target_kind TEXT NOT NULL,
    UNIQUE (source_file_id, build_profile_id, line, column, target, target_kind)
);

-- ADR-046: the call graph's edges.
CREATE TABLE function_call (
    id INTEGER PRIMARY KEY,
    function_record_id INTEGER NOT NULL REFERENCES function_record(id),
    build_profile_id TEXT NOT NULL,
    target_kind TEXT NOT NULL,
    target TEXT,
    count INTEGER NOT NULL,
    UNIQUE (function_record_id, build_profile_id, target_kind, target)
);

-- ADR-055: the functions used other than as the callee of a direct call.
CREATE TABLE symbol_reference (
    id INTEGER PRIMARY KEY,
    source_file_id INTEGER NOT NULL REFERENCES source_file(id),
    build_profile_id TEXT NOT NULL,
    name TEXT NOT NULL,
    target_kind TEXT NOT NULL,
    target TEXT,
    UNIQUE (source_file_id, build_profile_id, name, target_kind, target)
);

-- ADR-085: the uses of file-scope variables; of an initializer where there is no function.
CREATE TABLE variable_reference (
    id INTEGER PRIMARY KEY,
    source_file_id INTEGER NOT NULL REFERENCES source_file(id),
    function_record_id INTEGER REFERENCES function_record(id),
    build_profile_id TEXT NOT NULL,
    name TEXT NOT NULL,
    target_kind TEXT NOT NULL,
    target TEXT,
    usage TEXT NOT NULL
);
CREATE INDEX variable_reference_owner ON variable_reference (source_file_id);
CREATE INDEX variable_reference_name ON variable_reference (name);

-- ADR-109: where a use is written, in order by id; macro: its name is on the line, not the variable's.
CREATE TABLE variable_reference_position (
    id INTEGER PRIMARY KEY,
    variable_reference_id INTEGER NOT NULL REFERENCES variable_reference(id),
    path TEXT NOT NULL,
    line INTEGER NOT NULL,
    macro TEXT
);
CREATE INDEX variable_reference_position_owner
    ON variable_reference_position (variable_reference_id);

-- ADR-105: the variables with external linkage a file declares without defining them.
CREATE TABLE variable_declaration (
    id INTEGER PRIMARY KEY,
    source_file_id INTEGER NOT NULL REFERENCES source_file(id),
    build_profile_id TEXT NOT NULL,
    name TEXT NOT NULL,
    target_kind TEXT NOT NULL,
    target TEXT
);
CREATE INDEX variable_declaration_owner ON variable_declaration (source_file_id);

-- ADR-102: the names of variables and functions written where no build profile's units
-- gave them to the compiler; outside a function where there is no function. ADR-114: the
-- macro written there that leads to the name, if not the name itself.
CREATE TABLE uncompiled_name (
    id INTEGER PRIMARY KEY,
    source_file_id INTEGER NOT NULL REFERENCES source_file(id),
    function_record_id INTEGER REFERENCES function_record(id),
    line INTEGER NOT NULL,
    name TEXT NOT NULL,
    macro TEXT
);
CREATE INDEX uncompiled_name_owner ON uncompiled_name (source_file_id);
CREATE INDEX uncompiled_name_name ON uncompiled_name (name);

-- ADR-058: the units that compiled a function, and the values of those that differ.
CREATE TABLE function_translation_unit (
    id INTEGER PRIMARY KEY,
    function_record_id INTEGER NOT NULL REFERENCES function_record(id),
    build_profile_id TEXT NOT NULL,
    translation_unit TEXT NOT NULL,
    UNIQUE (function_record_id, build_profile_id, translation_unit)
);
CREATE TABLE translation_unit_value (
    function_translation_unit_id INTEGER NOT NULL
        REFERENCES function_translation_unit(id),
    metric_id TEXT NOT NULL,
    scope TEXT NOT NULL,
    value,
    numerator NUMERIC,
    denominator NUMERIC,
    formula_version TEXT NOT NULL,
    availability TEXT NOT NULL,
    unavailable_reason TEXT
);

-- ADR-065, ADR-071: `register_rule` is NULL when the access is of no register.
CREATE TABLE function_access (
    id INTEGER PRIMARY KEY,
    function_record_id INTEGER NOT NULL REFERENCES function_record(id),
    build_profile_id TEXT NOT NULL,
    line INTEGER NOT NULL,
    column INTEGER NOT NULL,
    kind TEXT NOT NULL,
    volatile INTEGER NOT NULL,
    register INTEGER NOT NULL,
    register_rule TEXT,
    register_pattern TEXT,
    macro TEXT,
    count INTEGER NOT NULL
);

-- ADR-068.
CREATE TABLE function_isr_evidence (
    id INTEGER PRIMARY KEY,
    function_record_id INTEGER NOT NULL REFERENCES function_record(id),
    build_profile_id TEXT NOT NULL,
    kind TEXT NOT NULL,
    detail TEXT NOT NULL
);

-- ADR-069, ADR-076: a suppression the tool wrote has no exclusion, and may have no reason.
CREATE TABLE finding (
    id INTEGER PRIMARY KEY,
    source_file_id INTEGER NOT NULL REFERENCES source_file(id),
    build_profile_id TEXT NOT NULL,
    standard TEXT NOT NULL,
    edition TEXT NOT NULL,
    rule_id TEXT NOT NULL,
    severity TEXT NOT NULL,
    line INTEGER NOT NULL,
    column INTEGER NOT NULL,
    macro TEXT,
    function_id TEXT,
    message TEXT NOT NULL,
    evidence_input INTEGER,
    suppressed INTEGER NOT NULL,
    suppression_reason TEXT,
    suppression_exclusion INTEGER
);
CREATE TABLE finding_availability (
    id INTEGER PRIMARY KEY,
    source_file_id INTEGER NOT NULL REFERENCES source_file(id),
    build_profile_id TEXT NOT NULL,
    availability TEXT NOT NULL,
    unavailable_reason TEXT,
    UNIQUE (source_file_id, build_profile_id)
);
