//! Model hook boundary. Provider targets own asset ids and the Ember
//! animation bridge. Never set Options.Invisible on the underlying entity.
use super::*;
pub(super) fn spawn(strategy: ModelHookStrategy, model: &str) -> Option<String> {
    match strategy {
        ModelHookStrategy::VanillaBase => None,
        ModelHookStrategy::ModelEngine => {
            Some(format!("model{{mid={model};i=true;h=true}} @self ~onSpawn"))
        }
        ModelHookStrategy::EmberEngine => {
            Some(format!("embermodel{{mid={model};i=true}} @self ~onSpawn"))
        }
    }
}
pub(super) fn animation(strategy: ModelHookStrategy, model: &str, slot: &str) -> Option<String> {
    match strategy {
        ModelHookStrategy::ModelEngine if identifier(slot) => {
            Some(format!("state{{mid={model};s={slot}}} @self"))
        }
        _ => None,
    }
}

#[test]
fn providers_are_mutually_exclusive_and_vanilla_never_emits_hooks() {
    use ModelHookStrategy::*;
    assert!(spawn(VanillaBase, "lantern").is_none());
    assert!(animation(VanillaBase, "lantern", "cast").is_none());
    assert_eq!(
        spawn(ModelEngine, "lantern").unwrap(),
        "model{mid=lantern;i=true;h=true} @self ~onSpawn"
    );
    assert_eq!(
        animation(ModelEngine, "lantern", "cast").unwrap(),
        "state{mid=lantern;s=cast} @self"
    );
    assert_eq!(
        spawn(EmberEngine, "lantern").unwrap(),
        "embermodel{mid=lantern;i=true} @self ~onSpawn"
    );
    assert!(animation(EmberEngine, "lantern", "cast").is_none());
}
