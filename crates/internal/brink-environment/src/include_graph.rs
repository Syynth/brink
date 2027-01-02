use std::collections::{BTreeMap, BTreeSet};

use brink_ir::FileId;

/// Works out each file's main file: the one whose folder the file's `INCLUDE`
/// paths start at, as in ink (#3837). That is `entry` for every file it
/// includes. Of the rest it is a file that no other includes, the first one in
/// `files` if several fit; and where files include each other in a circle, the
/// first of those.
///
/// `included_by_main` gives everything a file includes, however deep, if it is
/// the main file.
pub fn main_files(
    files: &[FileId],
    entry: Option<FileId>,
    mut included_by_main: impl FnMut(FileId) -> BTreeSet<FileId>,
) -> BTreeMap<FileId, FileId> {
    fn claim(mains: &mut BTreeMap<FileId, FileId>, main: FileId, included: &BTreeSet<FileId>) {
        mains.entry(main).or_insert(main);
        for &file in included {
            mains.entry(file).or_insert(main);
        }
    }

    let mut mains = BTreeMap::new();
    if let Some(entry) = entry.filter(|entry| files.contains(entry)) {
        claim(&mut mains, entry, &included_by_main(entry));
    }
    let mut left: Vec<(FileId, BTreeSet<FileId>)> = files
        .iter()
        .filter(|file| !mains.contains_key(file))
        .map(|&file| (file, included_by_main(file)))
        .collect();
    while !left.is_empty() {
        let mut inner = BTreeSet::new();
        for (file, included) in &left {
            inner.extend(included.iter().copied().filter(|other| other != file));
        }
        let circles_only = left.iter().all(|(file, _)| inner.contains(file));
        for (file, included) in &left {
            if circles_only || !inner.contains(file) {
                claim(&mut mains, *file, included);
            }
            if circles_only {
                break;
            }
        }
        left.retain(|(file, _)| !mains.contains_key(file));
    }
    mains
}

/// Tracks `INCLUDE` relationships between files.
///
/// Built by the `include_graph` tracked query in `brink-db`;
/// `PartialEq` (order-independent on the underlying maps) enables salsa
/// early-cutoff for dependents when edges are unchanged.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct IncludeGraph {
    /// file → files it includes
    forward: BTreeMap<FileId, Vec<FileId>>,
    /// file → files that include it
    reverse: BTreeMap<FileId, Vec<FileId>>,
}

impl IncludeGraph {
    /// Files that `file` includes.
    pub fn includes(&self, file: FileId) -> &[FileId] {
        self.forward.get(&file).map_or(&[], Vec::as_slice)
    }

    /// All files reachable from `entry` via forward `INCLUDE` edges
    /// (transitive), `entry` included. Returned as a [`BTreeSet`] so iteration
    /// is deterministic regardless of internal graph storage.
    pub fn reachable_from(&self, entry: FileId) -> BTreeSet<FileId> {
        let mut reachable = BTreeSet::new();
        let mut stack = vec![entry];
        while let Some(node) = stack.pop() {
            if !reachable.insert(node) {
                continue;
            }
            for &child in self.includes(node) {
                if !reachable.contains(&child) {
                    stack.push(child);
                }
            }
        }
        reachable
    }

    /// Every file joined to `file` by `INCLUDE`s in either direction, `file`
    /// included, in `FileId` order.
    pub fn joined_with(&self, file: FileId) -> Vec<FileId> {
        let mut joined = BTreeSet::new();
        let mut stack = vec![file];
        while let Some(node) = stack.pop() {
            if joined.insert(node) {
                stack.extend(self.includes(node));
                stack.extend(self.reverse.get(&node).into_iter().flatten());
            }
        }
        joined.into_iter().collect()
    }

    /// The main files of the stories that `file` is in: what reaches it by
    /// `INCLUDE` and isn't included itself. That's `file` if nothing includes
    /// it, or if the files include each other in a circle.
    pub fn main_files_of(&self, file: FileId) -> BTreeSet<FileId> {
        let (mut seen, mut mains) = (BTreeSet::new(), BTreeSet::new());
        let mut stack = vec![file];
        while let Some(node) = stack.pop() {
            if seen.insert(node) {
                match self.included_by(node) {
                    [] => drop(mains.insert(node)),
                    includers => stack.extend(includers),
                }
            }
        }
        if mains.is_empty() {
            mains.insert(file);
        }
        mains
    }

    pub fn new() -> Self {
        Self::default()
    }

    /// Replace the include set for `file`. Removes old edges and inserts new ones.
    pub fn update(&mut self, file: FileId, includes: Vec<FileId>) {
        // Remove old reverse edges
        if let Some(old_includes) = self.forward.remove(&file) {
            for target in &old_includes {
                if let Some(rev) = self.reverse.get_mut(target) {
                    rev.retain(|&f| f != file);
                }
            }
        }

        // Insert new reverse edges
        for &target in &includes {
            self.reverse.entry(target).or_default().push(file);
        }

        self.forward.insert(file, includes);
    }

    /// Files that include `file`.
    pub fn included_by(&self, file: FileId) -> &[FileId] {
        self.reverse.get(&file).map_or(&[], Vec::as_slice)
    }

    /// Return file IDs reachable from `entry` in topological order (included
    /// files before the files that include them).
    ///
    /// Uses a post-order DFS: children (includes) are visited before their
    /// parent, giving the correct "paste-before" order for ink `INCLUDE`.
    ///
    /// Only `entry` and what it includes, however deep. A `ProjectDb` can also
    /// hold files that aren't in the story, and their code must not get into it
    /// (#815).
    pub fn topological_order(&self, entry: FileId) -> Vec<FileId> {
        fn dfs(
            node: FileId,
            graph: &IncludeGraph,
            visited: &mut BTreeSet<FileId>,
            order: &mut Vec<FileId>,
        ) {
            if !visited.insert(node) {
                return;
            }
            for &child in graph.includes(node) {
                dfs(child, graph, visited, order);
            }
            order.push(node);
        }

        let mut visited = BTreeSet::new();
        let mut order = Vec::new();

        dfs(entry, self, &mut visited, &mut order);

        order
    }
}
