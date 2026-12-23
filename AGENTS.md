# Guidance for agents

These rules cover every change to this repository, and everything written about it.

## Write for the public

Treat everything in this repository as public: code, comments, documentation, commit messages and
pull request descriptions may all be read by anyone, with nothing else to go on.

- Write as if this repository knows nothing that is not, or will not be, on
  [docs.jamfox.com](https://docs.jamfox.com): every statement is one the docs make or one this
  repository shows.
- Refer only to what any reader can open: this repository,
  [`jamfoxhq/jamfox-rs`](https://github.com/jamfoxhq/jamfox-rs),
  [`jamfoxhq/jamfox-ts`](https://github.com/jamfoxhq/jamfox-ts),
  [`jamfoxhq/jamfox-cli`](https://github.com/jamfoxhq/jamfox-cli),
  [`jamfoxhq/docs-kit`](https://github.com/jamfoxhq/docs-kit),
  [`jamfoxhq/starter`](https://github.com/jamfoxhq/starter), the docs, and public sources such as
  published specifications, crates and npm packages.
- Don't name, link to, quote or describe any other repository, document, issue or pull request,
  whether or not you can see it. This includes issue and pull request numbers from anywhere but this
  repository.
- Don't describe how Jamfox is built, hosted, deployed or run: no infrastructure, services, hosts,
  accounts, internal tools, processes, people or plans. What a game sees of the platform, as this
  repository documents it, is fine.
- Don't carry over context from conversations, tickets or earlier sessions. When a change needs a
  reason, give one a reader of this repository can check from its contents.
- When you're unsure whether something is public, leave it out.

## Commits and pull requests

- **Conventional Commits.** Commit messages and pull request titles follow
  [Conventional Commits 1.0.0](https://www.conventionalcommits.org/en/v1.0.0/):
  `<type>(<optional scope>): <summary>`, such as `fix(stub): refuse an actor type containing a slash`.
  Use `feat`, `fix`, `docs`, `test`, `refactor`, `perf`, `build`, `ci` or `chore`. A change that
  breaks users adds `!` after the type or scope and a `BREAKING CHANGE:` footer saying what to do.
- **Write for a reader with no context.** Write commit messages and pull request descriptions for
  someone who finds them later with nothing but this repository: say what changed and why, in full
  sentences. Don't address anyone, and don't refer to conversations, sessions, reviewers, earlier
  drafts or "as discussed".
