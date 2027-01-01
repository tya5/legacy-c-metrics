//! `lcm impact --callers` (ADR-117): the direct calls, followed to the top in
//! each build profile.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use lcm_core::{ImpactCaller, ImpactFunctionRef, ImpactLimit, ImpactLimitReason};
use lcm_storage::{Error, ImpactFunction, StoredSnapshot};

use super::{Found, limit, written};
use crate::html::{Cell, Section};

/// What the snapshot says about calls, read once.
pub(super) struct Graph {
    /// By ID.
    functions: HashMap<String, ImpactFunction>,
    /// By a name of a function: the files that define one.
    defining: HashMap<String, Vec<String>>,
    /// By called function: (profile, caller).
    callers: HashMap<String, BTreeSet<(String, String)>>,
    /// By name: the profiles with an `ambiguous` call or use.
    ambiguous: HashMap<String, BTreeSet<String>>,
    /// By a function's name and file: (profile, the file that uses it as a value).
    values: HashMap<(String, String), BTreeSet<(String, String)>>,
}

/// A followed function and why the chain may not end at it.
type Followed = (ImpactCaller, Vec<String>);

impl Graph {
    pub(super) fn load(stored: &StoredSnapshot) -> Result<Self, Error> {
        let mut graph = Self {
            functions: HashMap::new(),
            defining: HashMap::new(),
            callers: HashMap::new(),
            ambiguous: HashMap::new(),
            values: HashMap::new(),
        };
        for (function, arms) in stored.functions()? {
            let names: BTreeSet<&String> = [&function.name, &function.effective_name]
                .into_iter()
                .flatten()
                .chain(&arms)
                .collect();
            for name in names {
                let files = graph.defining.entry(name.clone()).or_default();
                files.push(function.path.clone());
            }
            graph.functions.insert(function.id.clone(), function);
        }
        for (profile, caller, called) in stored.calls()? {
            let callers = graph.callers.entry(called).or_default();
            callers.insert((profile, caller));
        }
        for (profile, name) in stored.ambiguous_names()? {
            graph.ambiguous.entry(name).or_default().insert(profile);
        }
        for (profile, user, name, path) in stored.function_values()? {
            let users = graph.values.entry((name, path)).or_default();
            users.insert((profile, user));
        }
        Ok(graph)
    }

    pub(super) fn defining(&self, name: &str) -> &[String] {
        self.defining.get(name).map_or(&[], Vec::as_slice)
    }

    /// The direct callers of the function `id`, each with its profile.
    pub(super) fn callers_of(&self, id: &str) -> impl Iterator<Item = (&str, &ImpactFunction)> {
        self.callers
            .get(id)
            .into_iter()
            .flatten()
            .filter_map(|(profile, caller)| Some((profile.as_str(), self.functions.get(caller)?)))
    }

    /// The limits of calls to `function` that no call edge shows, in `only` or
    /// in every profile; and the same as text.
    pub(super) fn breaks(
        &self,
        function: &ImpactFunction,
        only: Option<&str>,
        limits: &mut BTreeSet<ImpactLimit>,
    ) -> Vec<String> {
        let wanted = |profile: &str| only.is_none_or(|only| only == profile);
        let mut why = BTreeSet::new();
        for name in [&function.name, &function.effective_name]
            .into_iter()
            .flatten()
        {
            for profile in self.ambiguous.get(name).into_iter().flatten() {
                if wanted(profile) {
                    why.insert(format!("ambiguous_name: {name}"));
                    limits.insert(ImpactLimit {
                        symbol: Some(name.clone()),
                        ..limit(profile.clone(), ImpactLimitReason::AmbiguousName)
                    });
                }
            }
            let key = (name.clone(), function.path.clone());
            for (profile, user) in self.values.get(&key).into_iter().flatten() {
                if wanted(profile) {
                    why.insert(format!("called_through_pointer: used in {user}"));
                    limits.insert(ImpactLimit {
                        path: Some(user.clone()),
                        entity_id: Some(function.id.clone()),
                        symbol: Some(name.clone()),
                        ..limit(profile.clone(), ImpactLimitReason::CalledThroughPointer)
                    });
                }
            }
        }
        why.into_iter().collect()
    }

    /// From `starts` (by profile), breadth first along the callers; a function
    /// is followed once. In the order of profile, step, path and function.
    pub(super) fn follow(
        &self,
        stored: &StoredSnapshot,
        starts: BTreeMap<String, BTreeSet<String>>,
        found: &mut Found,
    ) -> Result<Vec<Followed>, Error> {
        let mut uncompiled: HashMap<&str, Vec<String>> = HashMap::new();
        let mut followed = Vec::new();
        for (profile, starts) in starts {
            let mut seen: BTreeSet<&str> = BTreeSet::new();
            let mut next: Vec<&ImpactFunction> = starts
                .iter()
                .filter_map(|id| self.functions.get(id))
                .collect();
            seen.extend(next.iter().map(|function| function.id.as_str()));
            let mut step = 0;
            while !next.is_empty() {
                next.sort_by(|a, b| (&a.path, &a.id).cmp(&(&b.path, &b.id)));
                let mut after = Vec::new();
                for function in next {
                    let mut callers = Vec::new();
                    for (_, caller) in self.callers_of(&function.id).filter(|c| c.0 == profile) {
                        callers.push(ImpactFunctionRef {
                            path: caller.path.clone(),
                            entity_id: caller.id.clone(),
                            symbol: caller.name.clone(),
                        });
                        if seen.insert(&caller.id) {
                            after.push(caller);
                        }
                    }
                    callers.sort_unstable();
                    let files = match uncompiled.get(function.id.as_str()) {
                        Some(files) => files.clone(),
                        None => {
                            let files = self.uncompiled_files(stored, function)?;
                            uncompiled.insert(&function.id, files.clone());
                            files
                        }
                    };
                    let mut why = self.breaks(function, Some(&profile), &mut found.limits);
                    why.extend(files.iter().map(|file| format!("uncompiled: {file}")));
                    let one = ImpactCaller {
                        build_profile_id: profile.clone(),
                        path: function.path.clone(),
                        entity_id: function.id.clone(),
                        symbol: function.name.clone(),
                        module: None,
                        step,
                        callers,
                        uncompiled_files: files,
                    };
                    followed.push((one, why));
                }
                next = after;
                step += 1;
            }
        }
        Ok(followed)
    }

    /// ADR-102: the files with a name of `function` where no unit gave it to the
    /// compiler, as `lcm variables` lists them for a variable.
    fn uncompiled_files(
        &self,
        stored: &StoredSnapshot,
        function: &ImpactFunction,
    ) -> Result<Vec<String>, Error> {
        let mut files = BTreeSet::new();
        for name in [&function.name, &function.effective_name]
            .into_iter()
            .flatten()
        {
            let found = written(stored, name, Some(&function.path), self.defining(name))?;
            files.extend(found.into_iter().map(|one| one.path));
        }
        Ok(files.into_iter().collect())
    }
}

/// The table of `--format html`.
pub(super) fn section(followed: &[ImpactCaller], breaks: &[Vec<String>]) -> Section {
    let rows = followed
        .iter()
        .zip(breaks)
        .map(|(one, why)| {
            let callers = one.callers.iter().map(|caller| {
                let name = caller.symbol.as_ref().unwrap_or(&caller.entity_id);
                format!("{}: {name}", caller.path)
            });
            vec![
                Cell::Text(one.build_profile_id.clone()),
                Cell::Text(one.step.to_string()),
                Cell::Text(one.path.clone()),
                Cell::Text(one.symbol.clone().unwrap_or_default()),
                Cell::Text(one.module.clone().unwrap_or_default()),
                Cell::Lines(callers.collect()),
                Cell::Lines(why.clone()),
            ]
        })
        .collect();
    Section {
        id: "callers",
        title: "Callers",
        header: vec![
            "build_profile_id",
            "step",
            "path",
            "symbol",
            "module",
            "callers",
            "may have more callers",
        ],
        rows,
    }
}
