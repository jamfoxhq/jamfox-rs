//! The reference's pages, `docs/src/content/docs/`, as doctests: `cargo test` compiles every
//! `rust` block on them against this crate, and runs those not marked `no_run`, so that a sample
//! on a page is one that builds. `tests/reference.rs` checks that every page is named here, and
//! that each block says how it is checked. Only rustdoc's `--test` reads this module.

macro_rules! pages {
    ($($page:ident = $file:literal;)*) => {$(
        #[doc = include_str!(concat!("../docs/src/content/docs/", $file))]
        #[allow(dead_code)]
        struct $page;
    )*};
}

pages! {
    Index = "index.md";
    TheActorTrait = "actor.md";
    CtxAndSetup = "ctx.md";
    CommandsAndRefusals = "commands.md";
    PlayersAndViews = "players.md";
    StateAndTheStore = "state.md";
    ActorTypesAndKeys = "actor-types.md";
    MessagesBetweenActors = "messages.md";
    EndingAnActor = "ending.md";
    Timers = "timers.md";
    TheClockAndRandomness = "clock-and-randomness.md";
    AskingThePlatform = "platform.md";
    Testing = "testing.md";
    Errors = "errors.md";
    Recipes = "recipes.md";
    ApiIndex = "api.md";
}
