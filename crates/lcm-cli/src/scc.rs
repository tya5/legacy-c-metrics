//! Tarjan's strongly connected components, without recursion, shared by the
//! include graph (ADR-035) and the type dependency graph (ADR-062).

/// The strongly connected component of each node of the graph whose edges
/// are `targets` (each node's direct targets, by node number): equal numbers
/// for the nodes of one component. A component's number is greater than the
/// number of every other component it reaches (ADR-075 reads the components
/// in this order).
pub(crate) fn components(targets: &[Vec<u32>]) -> Vec<u32> {
    const UNVISITED: usize = usize::MAX;
    let nodes = targets.len();
    let mut index = vec![UNVISITED; nodes];
    let mut low = vec![0; nodes];
    let mut on_stack = vec![false; nodes];
    let mut stack = Vec::new();
    let mut component = vec![0; nodes];
    let mut components = 0;
    let mut next = 0;
    for root in 0..nodes {
        if index[root] != UNVISITED {
            continue;
        }
        index[root] = next;
        low[root] = next;
        next += 1;
        stack.push(root);
        on_stack[root] = true;
        // The depth-first path: each node and its next edge to follow.
        let mut path = vec![(root, 0)];
        while let Some(&(node, edge)) = path.last() {
            if let Some(&target) = targets[node].get(edge) {
                path.last_mut().expect("the path is not empty").1 += 1;
                let target = target as usize;
                if index[target] == UNVISITED {
                    index[target] = next;
                    low[target] = next;
                    next += 1;
                    stack.push(target);
                    on_stack[target] = true;
                    path.push((target, 0));
                } else if on_stack[target] {
                    low[node] = low[node].min(index[target]);
                }
                continue;
            }
            path.pop();
            if let Some(&(parent, _)) = path.last() {
                low[parent] = low[parent].min(low[node]);
            }
            if low[node] == index[node] {
                loop {
                    let member = stack.pop().expect("the component is on the stack");
                    on_stack[member] = false;
                    component[member] = components;
                    if member == node {
                        break;
                    }
                }
                components += 1;
            }
        }
    }
    component
}

#[cfg(test)]
mod tests {
    use super::components;

    /// A cycle through three nodes is one component; a node that only reaches
    /// it, a node with a self edge and an isolated node are each their own.
    #[test]
    fn cycles_are_one_component() {
        // 0 -> 1 -> 2 -> 3 -> 1, 4 -> 4, 5 has no edges.
        let component = components(&[vec![1], vec![2], vec![3], vec![1], vec![4], vec![]]);
        assert_eq!(component[1], component[2]);
        assert_eq!(component[2], component[3]);
        let mut distinct = component.clone();
        distinct.sort_unstable();
        distinct.dedup();
        assert_eq!(distinct.len(), 4);
        assert_ne!(component[0], component[1]);
        assert_ne!(component[4], component[5]);
    }

    /// A component's number is greater than the numbers of the components it
    /// reaches, whichever node the search starts from.
    #[test]
    fn a_component_is_numbered_after_what_it_reaches() {
        // 0 -> 3 -> {1 <-> 2} -> 4, and 5 -> 0.
        let component = components(&[vec![3], vec![2], vec![1, 4], vec![1], vec![], vec![0]]);
        assert!(component[5] > component[0]);
        assert!(component[0] > component[3]);
        assert!(component[3] > component[1]);
        assert_eq!(component[1], component[2]);
        assert!(component[2] > component[4]);
    }
}
