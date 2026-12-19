use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Split direction
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SplitDirection {
    /// Split horizontally (side by side)
    Horizontal,
    /// Split vertically (top/bottom)
    Vertical,
}

impl Default for SplitDirection {
    fn default() -> Self {
        Self::Horizontal
    }
}

/// Split pane in terminal
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SplitPane {
    pub id: Uuid,
    pub direction: SplitDirection,
    pub ratio: f32, // 0.0-1.0, proportion of space this pane takes
    pub children: Vec<SplitNode>,
    pub parent_id: Option<Uuid>,
}

impl SplitPane {
    /// Create a new split pane
    pub fn new(direction: SplitDirection, ratio: f32) -> Self {
        Self {
            id: Uuid::new_v4(),
            direction,
            ratio: ratio.clamp(0.1, 0.9),
            children: Vec::new(),
            parent_id: None,
        }
    }

    /// Add a child node
    pub fn add_child(&mut self, node: SplitNode) {
        self.children.push(node);
    }

    /// Remove a child node by ID
    pub fn remove_child(&mut self, id: Uuid) -> bool {
        if let Some(pos) = self.children.iter().position(|n| n.id() == id) {
            self.children.remove(pos);
            true
        } else {
            false
        }
    }

    /// Get child count
    pub fn child_count(&self) -> usize {
        self.children.len()
    }

    /// Check if pane is empty
    pub fn is_empty(&self) -> bool {
        self.children.is_empty()
    }
}

/// Split node - either a leaf (terminal) or a branch (split pane)
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum SplitNode {
    #[serde(rename = "leaf")]
    Leaf {
        id: Uuid,
        terminal_id: Uuid,
    },
    #[serde(rename = "branch")]
    Branch(SplitPane),
}

impl SplitNode {
    /// Get node ID
    pub fn id(&self) -> Uuid {
        match self {
            SplitNode::Leaf { id, .. } => *id,
            SplitNode::Branch(pane) => pane.id,
        }
    }

    /// Check if node is a leaf
    pub fn is_leaf(&self) -> bool {
        matches!(self, SplitNode::Leaf { .. })
    }

    /// Check if node is a branch
    pub fn is_branch(&self) -> bool {
        matches!(self, SplitNode::Branch(_))
    }

    /// Create a leaf node
    pub fn new_leaf(terminal_id: Uuid) -> Self {
        SplitNode::Leaf {
            id: Uuid::new_v4(),
            terminal_id,
        }
    }

    /// Create a branch node
    pub fn new_branch(direction: SplitDirection) -> Self {
        SplitNode::Branch(SplitPane::new(direction, 0.5))
    }
}

/// Split tree manager
#[derive(Debug)]
pub struct SplitTree {
    root: Option<SplitNode>,
}

impl SplitTree {
    /// Create a new empty split tree
    pub fn new() -> Self {
        Self { root: None }
    }

    /// Create a split tree with a single terminal
    pub fn with_terminal(terminal_id: Uuid) -> Self {
        Self {
            root: Some(SplitNode::new_leaf(terminal_id)),
        }
    }

    /// Split a node
    ///
    /// Returns the new split pane ID if successful
    pub fn split_node(&mut self, node_id: Uuid, direction: SplitDirection) -> Option<Uuid> {
        // Check if node exists
        if !self.node_exists(node_id) {
            return None;
        }

        // Create a new branch with the target node and a new leaf
        let new_branch_id = Uuid::new_v4();
        let new_leaf_id = Uuid::new_v4();

        // Replace the target node with a branch
        if let Some(ref mut root) = self.root {
            if Self::replace_node_with_branch(root, node_id, new_branch_id, direction, new_leaf_id)
            {
                return Some(new_branch_id);
            }
        }

        None
    }

    /// Check if node exists in tree
    fn node_exists(&self, node_id: Uuid) -> bool {
        if let Some(ref root) = self.root {
            Self::node_exists_recursive(root, node_id)
        } else {
            false
        }
    }

    /// Recursively check if node exists
    fn node_exists_recursive(node: &SplitNode, target_id: Uuid) -> bool {
        if node.id() == target_id {
            return true;
        }

        if let SplitNode::Branch(pane) = node {
            for child in &pane.children {
                if Self::node_exists_recursive(child, target_id) {
                    return true;
                }
            }
        }

        false
    }

    /// Replace a node with a branch containing it and a new leaf
    fn replace_node_with_branch(
        node: &mut SplitNode,
        target_id: Uuid,
        branch_id: Uuid,
        direction: SplitDirection,
        leaf_id: Uuid,
    ) -> bool {
        if node.id() == target_id {
            let original = node.clone();
            let new_leaf = SplitNode::Leaf {
                id: Uuid::new_v4(),
                terminal_id: leaf_id,
            };

            *node = SplitNode::Branch(SplitPane {
                id: branch_id,
                direction,
                ratio: 0.5,
                children: vec![original, new_leaf],
                parent_id: None,
            });

            return true;
        }

        if let SplitNode::Branch(ref mut pane) = node {
            for child in &mut pane.children {
                if Self::replace_node_with_branch(child, target_id, branch_id, direction, leaf_id)
                {
                    return true;
                }
            }
        }

        false
    }

    /// Close a node
    pub fn close_node(&mut self, node_id: Uuid) -> bool {
        if let Some(ref mut root) = self.root {
            Self::close_node_recursive(root, node_id)
        } else {
            false
        }
    }

    /// Recursively close a node
    fn close_node_recursive(node: &mut SplitNode, target_id: Uuid) -> bool {
        if let SplitNode::Branch(ref mut pane) = node {
            if pane.remove_child(target_id) {
                return true;
            }

            for child in &mut pane.children {
                if Self::close_node_recursive(child, target_id) {
                    return true;
                }
            }
        }

        false
    }

    /// Check if node is root
    fn is_root(&self, node_id: Uuid) -> bool {
        if let Some(ref root) = self.root {
            root.id() == node_id
        } else {
            false
        }
    }

    /// Get root node
    pub fn root(&self) -> Option<&SplitNode> {
        self.root.as_ref()
    }

    /// Get root node mutable
    pub fn root_mut(&mut self) -> Option<&mut SplitNode> {
        self.root.as_mut()
    }

    /// Find node by ID
    pub fn find_node(&self, node_id: Uuid) -> Option<&SplitNode> {
        self.root.as_ref().and_then(|root| Self::find_node_recursive(root, node_id))
    }

    /// Recursively find node
    fn find_node_recursive<'a>(node: &'a SplitNode, target_id: Uuid) -> Option<&'a SplitNode> {
        if node.id() == target_id {
            return Some(node);
        }

        if let SplitNode::Branch(pane) = node {
            for child in &pane.children {
                if let Some(found) = Self::find_node_recursive(child, target_id) {
                    return Some(found);
                }
            }
        }

        None
    }

    /// Get all leaf nodes (terminals)
    pub fn get_leaves(&self) -> Vec<Uuid> {
        let mut leaves = Vec::new();
        if let Some(ref root) = self.root {
            Self::collect_leaves(root, &mut leaves);
        }
        leaves
    }

    /// Recursively collect leaf nodes
    fn collect_leaves(node: &SplitNode, leaves: &mut Vec<Uuid>) {
        match node {
            SplitNode::Leaf { terminal_id, .. } => {
                leaves.push(*terminal_id);
            }
            SplitNode::Branch(pane) => {
                for child in &pane.children {
                    Self::collect_leaves(child, leaves);
                }
            }
        }
    }

    /// Resize a split pane
    pub fn resize_split(&mut self, pane_id: Uuid, new_ratio: f32) -> bool {
        if let Some(ref mut root) = self.root {
            Self::resize_split_recursive(root, pane_id, new_ratio)
        } else {
            false
        }
    }

    /// Recursively resize a split pane
    fn resize_split_recursive(node: &mut SplitNode, target_id: Uuid, new_ratio: f32) -> bool {
        if let SplitNode::Branch(ref mut pane) = node {
            if pane.id == target_id {
                pane.ratio = new_ratio.clamp(0.1, 0.9);
                return true;
            }

            for child in &mut pane.children {
                if Self::resize_split_recursive(child, target_id, new_ratio) {
                    return true;
                }
            }
        }

        false
    }
}

impl Default for SplitTree {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_split_tree_creation() {
        let tree = SplitTree::new();
        assert!(tree.root().is_none());
    }

    #[test]
    fn test_split_tree_with_terminal() {
        let terminal_id = Uuid::new_v4();
        let tree = SplitTree::with_terminal(terminal_id);

        assert!(tree.root().is_some());
        assert!(tree.root().unwrap().is_leaf());
    }

    #[test]
    fn test_split_node() {
        let terminal_id = Uuid::new_v4();
        let mut tree = SplitTree::with_terminal(terminal_id);

        let root_id = tree.root().unwrap().id();
        let split_id = tree.split_node(root_id, SplitDirection::Horizontal);

        assert!(split_id.is_some());
        assert!(tree.root().unwrap().is_branch());
    }

    #[test]
    fn test_get_leaves() {
        let terminal_id = Uuid::new_v4();
        let mut tree = SplitTree::with_terminal(terminal_id);

        let leaves = tree.get_leaves();
        assert_eq!(leaves.len(), 1);
        assert_eq!(leaves[0], terminal_id);
    }

    #[test]
    fn test_find_node() {
        let terminal_id = Uuid::new_v4();
        let tree = SplitTree::with_terminal(terminal_id);

        let root_id = tree.root().unwrap().id();
        let found = tree.find_node(root_id);

        assert!(found.is_some());
        assert_eq!(found.unwrap().id(), root_id);
    }

    #[test]
    fn test_resize_split() {
        let terminal_id = Uuid::new_v4();
        let mut tree = SplitTree::with_terminal(terminal_id);

        let root_id = tree.root().unwrap().id();
        tree.split_node(root_id, SplitDirection::Horizontal);

        if let Some(SplitNode::Branch(ref pane)) = tree.root() {
            let pane_id = pane.id;
            assert!(tree.resize_split(pane_id, 0.7));
        }
    }

    #[test]
    fn test_split_direction() {
        let terminal_id = Uuid::new_v4();
        let mut tree = SplitTree::with_terminal(terminal_id);

        let root_id = tree.root().unwrap().id();
        tree.split_node(root_id, SplitDirection::Vertical);

        if let Some(SplitNode::Branch(pane)) = tree.root() {
            assert_eq!(pane.direction, SplitDirection::Vertical);
        }
    }
}