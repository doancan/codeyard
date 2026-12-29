# Codeyard technical documentation

These documents describe how the editor is built **today**. Update them in the same change as the
code they describe.

| Document | Read it to learn |
| --- | --- |
| [user-guide.md](user-guide.md) | every feature and key, by area (the in-app shortcuts reference is complete) |
| [settings.md](settings.md) | every setting, its values and default (generated from the code) |
| [troubleshooting.md](troubleshooting.md) | common problems (SSH, language servers, schemas, `.http`) and how to report one |
| [environment.md](environment.md) | every `CODEYARD_*` environment variable |
| [decisions/](decisions/0001-agent-mode-keeps-project-windows.md) | why the design is the way it is: one record per decision that was hard to reverse ([0002: `Cancel` stops an exec](decisions/0002-cancel-stops-an-exec.md), [0003: profiling is samply only](decisions/0003-profiling-with-samply.md), [0004: receipts for terminal output](decisions/0004-terminal-output-receipts.md), [0005: a console host of our own on Windows](decisions/0005-bundled-console-host.md), [0006: dropped SSH sessions wait three hours](decisions/0006-dropped-ssh-sessions-wait-three-hours.md), [0007: deleted files on SSH hosts](decisions/0007-deleted-files-on-ssh-hosts.md), [0008: opening files from SSH terminals](decisions/0008-opening-files-from-ssh-terminals.md), [0010: terminal pictures are cells](decisions/0010-terminal-pictures-are-cells.md)) |
| [architecture.md](architecture.md) | crates, how the workbench is organised, stack choices, budgets and the gates that enforce them |
| [remote.md](remote.md) | SSH, the agent and its protocol, reconnecting, askpass, file transfer, `~/.ssh/config` editing |
| [containers.md](containers.md) | optional container module, Docker workflows and research on Apple Container, WSL Containers and Windows guests |
| [web-preview.md](web-preview.md) | optional HTML/CSS/JavaScript server, browser live refresh, local/SSH/container support and serving boundaries |
| [editor-services.md](editor-services.md) | schemas, spell check, merge editor, pull requests, `.http`, log follow: how each one works and where it stops |
| [language-services.md](language-services.md) | explicit local/SSH language-service installation, pinned packages/runtime, cancellation, trust and recovery |
| [file-icons.md](file-icons.md) | the file icon sets, where they come from, how a name finds its icon and how to rebuild them |
| [design-tokens.md](design-tokens.md) | colour roles, themes and how tokens become Rust constants |
| [accessibility.md](accessibility.md) | the AccessKit tree on macOS and Windows, motion and contrast, what is verified, what is missing |
| [platforms.md](platforms.md) | what runs and what has been verified on macOS, Linux and Windows |
| [testing.md](testing.md) | test layers, hermetic rules, fuzzing, hardening practice |
| [production-readiness.md](production-readiness.md) | readiness findings, implementation plan, validation evidence and platform limits |
| [ui-readiness.md](ui-readiness.md) | workbench resize, status bar, terminal, Git and resource panel review and validation |
| [product-quality-plan.md](product-quality-plan.md) | 2026-10-28 native product findings, prioritized development batches and acceptance criteria |
| [product-quality-report.md](product-quality-report.md) | delivered Rust/product fixes, integration scope, native walkthrough and validation evidence |
| [core-workflows-delivery.md](core-workflows-delivery.md) | acceptance requirements and validation evidence for eleven core workflow deliveries |
| [plugin-architecture.md](plugin-architecture.md) | the extension platform design (runtime, permissions, registry, performance targets, roadmap) |
| [extensions-spike.md](extensions-spike.md) | the Phase 2 exthost spike: cold start, memory and hot reload measured, and the decisions taken from them |
| [extension-verification.md](extension-verification.md) | the extension verification record: which exit criteria were tested on which revision, and the checks still outstanding |
| [registry.md](registry.md) | the extension registry: signed index format, client verification, operator commands, running the public registry (hosting, keys, backups, canary, runbook) |
| [registry-setup-checklist.md](registry-setup-checklist.md) | what the owner buys, creates and sends back to put the public registry online, and the go-live order |
| [extensions/README.md](extensions/README.md) | the extension author documentation: guides, SDKs, `cyx` and the generated references |
| [extensions/developer-guide.md](extensions/developer-guide.md) | how to write, test and publish an extension |
| [settings-help.md](settings-help.md) | the **?** help of every setting: where the text lives, how to add or translate it, how settings are grouped |
| [translating.md](translating.md) | adding a language, the translation file format, plurals, quality bar, adding UI text |
| [releasing.md](releasing.md) | the release workflow, the manual fallback, signing and the update key |

`settings.md` is generated (`UPDATE_DOCS=1 cargo test -p app docs_reference`); `scripts/docs-check.sh` and the `docs_*` tests fail
when a document and the code disagree. The project overview is the root `README.md`; the change history is `CHANGELOG.md`.
