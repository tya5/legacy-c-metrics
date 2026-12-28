//! ADR-079: `TEXT_SIZE`, `DATA_SIZE`, `BSS_SIZE` and `BINARY_SIZE` of each linked ELF
//! file of each profile, from the sections that occupy memory.

use std::fs::File;
use std::io::{self, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use lcm_core::{
    ArtifactSection, ArtifactSectionClass, ArtifactSnapshot, EntityKind, EvidenceInput,
    EvidenceKind, MetricValue, Scope,
};
use lcm_evidence::{ElfError, ImageSection, SectionClass};
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::analyze::{build_metric, root_relative};
use crate::compile_commands::Profile;
use crate::failure::Failure;
use crate::source_metrics::Reading;

/// The artifacts of one analysis and their evidence inputs.
#[derive(Default)]
pub(crate) struct ArtifactEvidence {
    pub(crate) artifacts: Vec<ArtifactSnapshot>,
    pub(crate) inputs: Vec<EvidenceInput>,
}

impl ArtifactEvidence {
    /// Read every `artifacts` file of the profile; the inputs get the IDs from
    /// `next_input` on. A file that cannot be read or is not a linked ELF image
    /// is an `invalid_evidence` input error, naming the file.
    pub(crate) fn load_profile(
        &mut self,
        profile: &Profile,
        root: &Path,
        next_input: &mut u32,
    ) -> Result<(), Failure> {
        // The ids follow the order of the paths the snapshot records.
        let mut recorded: Vec<(String, &PathBuf)> = profile
            .artifacts
            .iter()
            .map(|file| {
                let path = root_relative(root, file)
                    .unwrap_or_else(|_| file.to_string_lossy().replace('\\', "/"));
                (path, file)
            })
            .collect();
        recorded.sort();
        for (path, file) in recorded {
            let (sha256, sections) = read(&profile.id, file)?;
            let id = *next_input;
            *next_input += 1;
            let values = sizes(&profile.id, file, &path, id, &sections)?;
            self.inputs.push(EvidenceInput {
                id,
                kind: EvidenceKind::Artifact,
                build_profile_id: profile.id.clone(),
                path: path.clone(),
                sha256,
                tool: None,
                tool_version: None,
                standard: None,
                run: None,
                other_kinds: None,
                unmatched: 0,
            });
            self.artifacts.push(ArtifactSnapshot {
                build_profile_id: profile.id.clone(),
                path,
                evidence_input: id,
                sections: sections
                    .into_iter()
                    .map(|section| ArtifactSection {
                        name: section.name,
                        size: section.size,
                        class: match section.class {
                            SectionClass::Text => ArtifactSectionClass::Text,
                            SectionClass::Data => ArtifactSectionClass::Data,
                            SectionClass::Bss => ArtifactSectionClass::Bss,
                        },
                    })
                    .collect(),
                values,
            });
        }
        Ok(())
    }
}

fn invalid(profile: &str, file: &Path, message: String) -> Failure {
    Failure::input(
        "invalid_evidence",
        message,
        json!({"build_profile_id": profile, "path": file.to_string_lossy(), "line": null}),
    )
}

/// The hash of the file and its sections, without holding the file in memory.
fn read(profile: &str, file: &Path) -> Result<(String, Vec<ImageSection>), Failure> {
    let cannot = |err: io::Error| {
        invalid(
            profile,
            file,
            format!("cannot read {}: {err}", file.display()),
        )
    };
    let mut handle = File::open(file).map_err(cannot)?;
    let length = handle.metadata().map_err(cannot)?.len();
    let sections = lcm_evidence::image_sections(&mut handle, length).map_err(|err| match err {
        ElfError::Io(err) => cannot(err),
        ElfError::Invalid(why) => invalid(profile, file, format!("{} {why}", file.display())),
    })?;
    handle.seek(SeekFrom::Start(0)).map_err(cannot)?;
    let mut hash = Sha256::new();
    io::copy(&mut handle, &mut hash).map_err(cannot)?;
    Ok((format!("sha256:{:x}", hash.finalize()), sections))
}

/// The four values of one artifact.
fn sizes(
    profile: &str,
    file: &Path,
    path: &str,
    input: u32,
    sections: &[ImageSection],
) -> Result<Vec<MetricValue>, Failure> {
    let (mut text, mut data, mut bss) = (0u64, 0u64, 0u64);
    // The sum of all sizes is bounded, so every stored number is a signed 64-bit one.
    let mut all = 0u64;
    for section in sections {
        all = all
            .checked_add(section.size)
            .filter(|&all| i64::try_from(all).is_ok())
            .ok_or_else(|| {
                invalid(
                    profile,
                    file,
                    format!(
                        "{} has sections of more than 2^63-1 bytes together",
                        file.display()
                    ),
                )
            })?;
        match section.class {
            SectionClass::Text => text += section.size,
            SectionClass::Data => data += section.size,
            SectionClass::Bss => bss += section.size,
        }
    }
    [
        ("TEXT_SIZE", text),
        ("DATA_SIZE", data),
        ("BSS_SIZE", bss),
        ("BINARY_SIZE", text + data),
    ]
    .into_iter()
    .map(|(metric, size)| {
        let mut value = build_metric(
            metric,
            Scope::Ext,
            EntityKind::Artifact,
            path,
            Some(profile),
            Reading::available(size.into()),
        )?;
        value.measured = true;
        value.evidence_inputs = vec![input];
        Ok(value)
    })
    .collect()
}
