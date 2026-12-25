//! ADR-035: one profile's include graph, the union of its units' edges, and
//! the values of a file computed from it.

use std::collections::HashSet;

/// A node of the include graph.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Node {
    /// A file below the root, by its ledger number.
    File(u32),
    /// A file outside the root, by the number of the name written for it.
    External(u32),
}

/// One profile's include graph.
pub(crate) struct Graph {
    /// Each file's distinct direct targets, by ledger number.
    targets: Vec<Vec<Node>>,
    /// The number of distinct files with an edge to each file.
    fan_in: Vec<u32>,
    /// Each file is in a strongly connected component of two or more files,
    /// or has an edge to itself.
    circular: Vec<bool>,
}

impl Graph {
    /// The graph of `targets`: each file's distinct direct targets, sorted,
    /// by ledger number. Only analyzed files have edges.
    pub(crate) fn new(targets: Vec<Vec<Node>>) -> Self {
        let mut fan_in = vec![0; targets.len()];
        for node in targets.iter().flatten() {
            if let Node::File(target) = node {
                fan_in[*target as usize] += 1;
            }
        }
        let circular = circular(&targets);
        Self {
            targets,
            fan_in,
            circular,
        }
    }

    /// `INCLUDE_FAN_OUT`.
    pub(crate) fn fan_out(&self, file: u32) -> usize {
        self.targets[file as usize].len()
    }

    /// `INCLUDE_FAN_IN`.
    pub(crate) fn fan_in(&self, file: u32) -> u32 {
        self.fan_in[file as usize]
    }

    /// `CIRCULAR_INCLUDE_COUNT`.
    pub(crate) fn circular(&self, file: u32) -> bool {
        self.circular[file as usize]
    }

    /// `RECURSIVE_INCLUDE_COUNT`: the distinct nodes reachable from `file`
    /// other than itself. External nodes are leaves.
    pub(crate) fn reachable(&self, file: u32) -> usize {
        let mut seen = HashSet::new();
        let mut next = vec![Node::File(file)];
        while let Some(node) = next.pop() {
            let Node::File(from) = node else { continue };
            for &target in &self.targets[from as usize] {
                if seen.insert(target) {
                    next.push(target);
                }
            }
        }
        seen.len() - usize::from(seen.contains(&Node::File(file)))
    }
}

/// Tarjan's strongly connected components over the file nodes, without
/// recursion: which files are in a component of two or more, or have an edge
/// to themselves.
fn circular(targets: &[Vec<Node>]) -> Vec<bool> {
    const UNVISITED: usize = usize::MAX;
    let files = targets.len();
    let mut index = vec![UNVISITED; files];
    let mut low = vec![0; files];
    let mut on_stack = vec![false; files];
    let mut stack = Vec::new();
    let mut circular = vec![false; files];
    let mut next = 0;
    for root in 0..files {
        if index[root] != UNVISITED {
            continue;
        }
        index[root] = next;
        low[root] = next;
        next += 1;
        stack.push(root);
        on_stack[root] = true;
        // The depth-first path: each file and its next edge to follow.
        let mut path = vec![(root, 0)];
        while let Some(&(file, edge)) = path.last() {
            if let Some(&node) = targets[file].get(edge) {
                path.last_mut().expect("the path is not empty").1 += 1;
                let Node::File(target) = node else { continue };
                let target = target as usize;
                if target == file {
                    circular[file] = true;
                }
                if index[target] == UNVISITED {
                    index[target] = next;
                    low[target] = next;
                    next += 1;
                    stack.push(target);
                    on_stack[target] = true;
                    path.push((target, 0));
                } else if on_stack[target] {
                    low[file] = low[file].min(index[target]);
                }
                continue;
            }
            path.pop();
            if let Some(&(parent, _)) = path.last() {
                low[parent] = low[parent].min(low[file]);
            }
            if low[file] == index[file] {
                let mut component = Vec::new();
                loop {
                    let member = stack.pop().expect("the component is on the stack");
                    on_stack[member] = false;
                    component.push(member);
                    if member == file {
                        break;
                    }
                }
                if component.len() >= 2 {
                    for member in component {
                        circular[member] = true;
                    }
                }
            }
        }
    }
    circular
}

#[cfg(test)]
mod tests {
    use super::{Graph, Node};

    /// ADR-035: a cycle through three files marks each, a file that only
    /// reaches the cycle is not in it, a self edge marks its file, and
    /// reachability stops at external nodes.
    #[test]
    fn cycles_self_edges_and_reachability() {
        use Node::{External, File};
        // 0 -> 1 -> 2 -> 3 -> 1, 3 -> <x>, 4 -> 4, 5 has no edges.
        let graph = Graph::new(vec![
            vec![File(1)],
            vec![File(2)],
            vec![File(3)],
            vec![File(1), External(0)],
            vec![File(4)],
            vec![],
        ]);
        let circular: Vec<_> = (0..6).map(|file| graph.circular(file)).collect();
        assert_eq!(circular, [false, true, true, true, true, false]);
        let reachable: Vec<_> = (0..6).map(|file| graph.reachable(file)).collect();
        assert_eq!(reachable, [4, 3, 3, 3, 0, 0]);
        let fan_in: Vec<_> = (0..6).map(|file| graph.fan_in(file)).collect();
        assert_eq!(fan_in, [0, 2, 1, 1, 1, 0]);
    }
}
