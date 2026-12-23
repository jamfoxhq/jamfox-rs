// The Rust SDK's reference, a version of the product "rust" on docs.jamfox.com: built at a release's
// tag with `npx astro build --base /rust/v<version>`, which the kit requires of a product's build.
import starlight from "@astrojs/starlight";
import { defineConfig } from "astro/config";
import jamfoxDocs from "jamfox-docs-kit";

export default defineConfig({
  site: "https://docs.jamfox.com",
  integrations: [
    starlight({
      title: "Jamfox Rust SDK",
      description:
        "The reference for the jamfox crate, the Rust SDK a Jamfox game's actors are written with: the Actor trait, Ctx, commands, players, state and the store, actor types and keys, messages between actors, timers, the test API and every error, with compiled samples.",
      sidebar: [
        {
          label: "Writing an actor",
          items: ["actor", "ctx", "commands", "players", "state"],
        },
        {
          label: "Several actors",
          items: ["actor-types", "messages", "ending"],
        },
        {
          label: "Time, chance and the platform",
          items: ["timers", "clock-and-randomness", "platform"],
        },
        { label: "Testing", items: ["testing"] },
        { label: "Looking things up", items: ["errors", "api", "recipes"] },
      ],
      plugins: [jamfoxDocs({ product: "rust" })],
    }),
  ],
});
