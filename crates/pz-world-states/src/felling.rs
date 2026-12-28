//! Trees that fall: `IsoTree.toppleTree`, the wood they leave
//! (`dropWood`) and the stumps of the biggest ones (`IsoTreeJumbo`).

use pz_pathfind::mover::ObjectRef;
use pz_world::objects::ObjectKind;

use crate::StatesWorldAdapter;

/// The kinds with a very big tree, in the order of their stumps, and
/// whether they keep their leaves all year.
const BIG_TREES: [(&str, bool); 11] = [
    ("e_redmaple", false),
    ("e_easternredbud", false),
    ("e_dogwood", false),
    ("e_cockspurhawthorn", false),
    ("e_carolinasilverbell", false),
    ("e_americanlinden", false),
    ("e_canadianhemlock", true),
    ("e_americanholly", true),
    ("e_yellowwood", false),
    ("e_virginiapine", true),
    ("e_riverbirch", false),
];

/// `Jumbos.get(name).stump()`: what a very big tree leaves in the ground.
fn stump_of(tree: &str) -> Option<String> {
    let (kind, picture) = tree.rsplit_once("_1_")?;
    let picture: usize = picture.parse().ok()?;
    let (name, size) = ["JUMBOXXL", "JUMBOXL"].iter().find_map(|s| Some((kind.strip_suffix(s)?, *s)))?;
    let i = BIG_TREES.iter().position(|(n, _)| *n == name)?;
    if picture >= if BIG_TREES[i].1 { 2 } else { 6 } {
        return None;
    }
    let snowy = if picture == 1 { 32 } else { 0 };
    Some(format!("e_stumps_{size}_{}", i % 8 + 8 + snowy + i / 8 * 64))
}

/// Whether the kind of tree gives something besides wood.
fn fruit(tree: &str, season: Option<&str>) -> (bool, bool, bool) {
    let old = |pictures: &[&str]| tree.strip_prefix("vegetation_trees_01_").is_some_and(|n| pictures.contains(&n));
    let kind = tree.to_lowercase();
    let acorn = kind.contains("oak") || old(&["13", "14", "15"]);
    let pinecone = kind.contains("pine") || old(&["08", "09", "010", "011"]);
    (acorn, pinecone, kind.contains("holly") && matches!(season, Some("Autumn" | "Winter")))
}

impl StatesWorldAdapter<'_> {
    /// `toppleTree(owner)`: only heard when somebody felled it.
    pub(crate) fn fell_tree(&mut self, r: ObjectRef, by_somebody: bool) {
        let Some(tree) = self.object_ref(r) else { return };
        let (name, logs) = {
            let tree = tree.borrow();
            let ObjectKind::Tree(t) = &tree.kind else { return };
            (self.env().sprite_name(&tree).unwrap_or_default(), t.log_yield)
        };
        let square = (r.x, r.y, r.z);
        if by_somebody {
            self.engine.play_world_sound("FallingTree", square);
        }
        self.remove_object(r, false);
        self.drop_wood(square, &name, logs);
        if let Some(stump) = stump_of(&name).filter(|s| self.sprites.named_map.contains_key(s)) {
            self.add_tile_object(square, &stump, -1);
        }
        self.engine.on_container_update();
    }

    /// `dropWood()`.
    fn drop_wood(&mut self, square: (i32, i32, i32), tree: &str, logs: i32) {
        let (acorn, pinecone, holly) = fruit(tree, self.engine.season_name());
        let odds = (6 - logs).min(4);
        // One time in `n`, always when that is none.
        let lucky = |w: &mut Self, n: i32| n <= 1 || w.engine.rand().next(n) == 0;
        let drop = |w: &mut Self, item: &str| w.drop_new_item(square, item, 0.0, 0.0, None);
        match logs {
            1 => drop(self, "Base.TreeBranch2"),
            2 => {
                drop(self, "Base.Sapling");
                drop(self, "Base.Log");
            }
            _ => {}
        }
        for i in 0..if logs > 2 { logs - 1 } else { 0 } {
            drop(self, "Base.Log");
            for (gives, n, item) in [
                (i > 2, odds, "Base.LargeBranch"),
                (i > 2, odds / 2, "Base.Sapling"),
                (acorn, odds * 2, "Base.Acorn"),
                (pinecone, odds, "Base.Pinecone"),
                (holly, odds * 2, "Base.HollyBerry"),
            ] {
                if gives && lucky(self, n) {
                    drop(self, item);
                }
            }
        }
        for _ in 0..logs {
            for item in ["Base.TreeBranch2", "Base.Twigs"] {
                if lucky(self, odds) {
                    drop(self, item);
                }
            }
        }
        drop(self, "Base.Splinters");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_biggest_trees_leave_a_stump() {
        assert_eq!(stump_of("e_redmapleJUMBOXL_1_0").as_deref(), Some("e_stumps_JUMBOXL_8"));
        assert_eq!(stump_of("e_redmapleJUMBOXL_1_1").as_deref(), Some("e_stumps_JUMBOXL_40"));
        assert_eq!(stump_of("e_riverbirchJUMBOXXL_1_5").as_deref(), Some("e_stumps_JUMBOXXL_74"));
        // An evergreen has no other pictures; the rest are no big trees.
        assert_eq!(stump_of("e_virginiapineJUMBOXL_1_2"), None);
        assert_eq!(stump_of("e_redmapleJUMBO_1_0"), None);
        assert_eq!(stump_of("vegetation_trees_01_13"), None);
    }

    #[test]
    fn some_trees_have_more_than_wood() {
        assert_eq!(fruit("vegetation_trees_01_13", None), (true, false, false));
        assert_eq!(fruit("e_virginiapine_1_3", None), (false, true, false));
        assert_eq!(fruit("e_americanholly_1_3", Some("Winter")), (false, false, true));
        assert_eq!(fruit("e_americanholly_1_3", Some("Summer")), (false, false, false));
    }
}
