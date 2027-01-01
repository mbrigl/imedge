# Security Policy

## Reporting a vulnerability

Please report security vulnerabilities **privately**. Do not open a public issue or pull request.

- Use GitHub's
  [private vulnerability reporting](https://docs.github.com/en/code-security/security-advisories/guidance-on-reporting-and-writing-information-about-vulnerabilities/privately-reporting-a-security-vulnerability)
  of this repository: **Security → Report a vulnerability** at
  <https://github.com/mbrigl/imedge/security/advisories/new>.

Please include enough detail to reproduce the issue: affected version or commit, steps, and
impact. We aim to acknowledge reports within a reasonable time frame and will coordinate a fix and
disclosure with you.

## Agent execution

These properties shape the security posture of the coding agents working here:

- **The Dev Container has no access to the host container engine.** The agents run inside the Dev
  Container defined in [`.devcontainer/devcontainer.json`](.devcontainer/devcontainer.json). The
  host Docker or Podman socket is **not** mounted into the container
  ([NUC-container-hides-host-daemon §2](docs/adr/NUC-container-hides-host-daemon.md)), so code
  or agents running inside cannot control the host engine. Host containers are managed from a
  host-side VS Code extension (see [`CONTRIBUTING.md`](CONTRIBUTING.md#host-container-management)),
  which keeps that capability outside the container's reach. The container is still not a strong
  security boundary, so run only agents and code you trust in it.
- **Nothing leaves the machine without a human.** The rule is
  [NUC-main-only-via-pr §2](docs/adr/NUC-main-only-via-pr.md). It is documentation: no file in the
  repository can stop an agent from running `git push`, and a tool's own configuration enforces
  none. Authentication uses the web flow of `gh` with no stored tokens. What the repository's own
  git hooks guarantee for every agent and every human, and what bypasses each, is under
  [Git hooks](CONTRIBUTING.md#git-hooks) in the contributing guide.
- **The specification and the decision record change only by human decision**
  ([NUC-decisions-are-proposed-then-accepted §5](docs/adr/NUC-decisions-are-proposed-then-accepted.md)
  and [NUC-documents-are-fixed §2](docs/adr/NUC-documents-are-fixed.md)). The gate is
  [`.github/CODEOWNERS`](.github/CODEOWNERS) together with the Code-Owner review requirement listed
  under [**Repository settings**](CONTRIBUTING.md#repository-settings). It does not stop the edit;
  it routes it to a human before it reaches `main`, and it holds for every agent alike. Two limits
  are worth knowing. [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) is deliberately not gated,
  because [§5](AGENTS.md#5-quality-bar--definition-of-done) requires it to be updated in the same
  change as the structure it describes. And a code owner GitHub does not know matches nobody, so the
  file enforces nothing until it carries a real handle.

## Secrets

The rule is in [`AGENTS.md` §7](AGENTS.md#7-secrets), and that wording governs;
[GitHub's own guidance](https://docs.github.com/en/authentication/keeping-your-account-secure/removing-sensitive-data-from-a-repository)
also puts rotation first and history rewriting as cleanup. This section records what the
repository's own configuration does about it, which is less than the rule asks.

Two mechanisms keep environment files out of the way. [`.gitignore`](.gitignore) leaves `.env*`
untracked in every directory, with a secrets-free `.env.example` as the one tracked exception.
[`.claude/settings.json`](.claude/settings.json) denies Claude Code read access to the same
pattern, so their contents cannot reach the agent's context and from there a file, a commit
message, or a log.

Three limits are worth knowing. The deny pattern also covers a tracked `.env.example`, whose shape
an agent is told rather than shown. It is a permission rule on one agent's file-reading tool, not a
sandbox, and it reaches no other agent; for an agent without an equivalent mechanism the rule is
documentation only, as with the git rules above. And the two together are not enforcement of the
rule: they close one path for one agent. A secret that arrives by any other path (typed into a
commit message, echoed by a workflow step, pasted into an ADR) is caught by review or by GitHub's
[secret scanning with push protection](https://docs.github.com/en/code-security/secret-scanning/introduction/about-secret-scanning),
which is a repository setting (see [**Repository settings**](CONTRIBUTING.md#repository-settings))
and does nothing until a maintainer enables it. No check in this repository looks for a secret: a
regex scan written by hand would be false confidence rather than enforcement, and a
scanning toolchain is a dependency a project adds through an ADR of its own once it has credentials
the built-in patterns miss.

## Actions in the workflows

The workflows run first-party actions referenced by major version tag, and
[`.github/dependabot.yml`](.github/dependabot.yml) raises a pull request when one publishes a new
major. A tag is mutable: whoever controls the action's repository can repoint it. Whether to pin
by commit SHA instead is the project's decision; the sensor
`nuc sense action-refs`
reports the forms in use and a mix of them to the reviewer. Once the project has decided, the same
sensor run with `--require` fails on every reference outside the decided form. This project keeps
the major tags
([OPS-actions-pinned-by-major-tag](docs/adr/OPS-actions-pinned-by-major-tag.md)), and a
`[[check]]` table of [`nuc.toml`](nuc.toml) runs `nuc sense action-refs --require major-tag`.

## Supported versions

Security fixes land on the default branch, and only its latest state is supported: an earlier
release is not patched. A project that supports more than that says here which releases receive
fixes.
