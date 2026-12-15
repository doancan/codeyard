# Extension verification record · 2026-12-16

Candidate [d4e53aff](https://github.com/doancan/codeyard/commit/d4e53aff70b151befbfa37fee124e7c9865a324b)
on Windows, version 0.16.3. The [candidate CI run](https://github.com/doancan/codeyard/actions/runs/49653416051)
is tracked separately. The results below come from local runs. Historical Mac observations have their own revisions.

## Platform exit criteria [#35](https://github.com/doancan/codeyard/issues/35)

| Criterion | Evidence | Outstanding |
| --- | --- | --- |
| 1. First publication | [Author trial](https://github.com/doancan/codeyard/issues/148#issuecomment-7000432305) on macOS v0.12.1 and Windows example packages below | Time a new author's theme and command through publication against the 10 and 15 minute targets. |
| 2. Inactive startup | 100 locally installed code packages, zero extension processes, zero registry and extension HTTP requests, no compilation in the startup test below | Repeat with a working sandbox on the reference Mac and measure idle memory and startup time. |
| 3. Permission denial | Local broker read and write tests below. SDK tests `denied_prints_the_fix` and `an_untrusted_folder_names_the_fix` passed. | Confirm the user-facing remediation in the release walkthrough. |
| 4. Revocation | Local `a_revoked_version_stops_within_one_index_fetch` passed. | Three consecutive production observations and installed-client timing under [#70](https://github.com/doancan/codeyard/issues/70). |
| 5. Local and remote parity | [Earlier Mac run](https://github.com/doancan/codeyard/issues/101#issuecomment-7000565296) on v0.12.1 plus PR #336 covered declared and undeclared reads through test sshd. | Repeat with candidate binaries and a disposable SSH host. No live SSH session was used here. |
| 6. Two releases | Historical comparisons below | Two release IDs with complete, passing reference-Mac comparisons and no waivers. |

## Signed registry and Market [#44](https://github.com/doancan/codeyard/issues/44)

The public endpoint returned verified root 1 and index 100 with the built-in two-of-three trust configuration.
The Windows release build at [6cf096db](https://github.com/doancan/codeyard/commit/6cf096dbc4dcbd2fd9a68e662dc11fe0db78763f)
measured 10,002 entries and 40 keys. Search p95 was 3.013 ms against the 16 ms ceiling. Frame p95 was
33.026 ms. Run [the standalone scenario](../scripts/perf/README.md) to repeat the measurement.

| Check | Passing local tests |
| --- | --- |
| Publisher and index integrity | `pins_compare_whole_identities`, `another_registrys_keys_refuse_everything`, `a_new_index_is_read_and_an_older_copy_is_refused` |
| Staleness | `a_stale_index_is_marked_not_refused` and `a_new_publisher_and_a_stale_index_are_called_out`. The index remains readable. Review defaults to cancellation. |
| Consent and waiting period | `an_update_that_adds_a_permission_waits_for_the_card`, `code_waits_48_hours_unless_the_user_or_the_registry_says_now` |
| Withdrawal and repair | `a_yanked_version_goes_back_without_a_restart`, `a_yank_repairs_a_damaged_previous_package_before_switching` |
| Idle requests | `no_request_without_an_extension_from_a_registry`, `registry_details_toggle_without_fetching_or_changing_results` |

The [December 15 canary](https://github.com/doancan/codeyard/actions/runs/49484328461) failed during revocation.
The runner received empty host and known-hosts settings. The updated workflow checks configuration before
publishing. Local simulations passed at 17 and 7,200 seconds and failed as expected at 7,201 seconds or
with no visibility at the deadline. Follow the [canary procedure](registry.md#the-canary) for production timing.
[Owner checks #235](https://github.com/doancan/codeyard/issues/235) still include deployment records,
ceremony sign-off, isolated restore, expiry and rotation tests.

## Runtime [#45](https://github.com/doancan/codeyard/issues/45) and broker [#101](https://github.com/doancan/codeyard/issues/101)

| Acceptance criterion | Windows result and scope | Other evidence or remaining check |
| --- | --- | --- |
| AC1 | `many_installed_code_extensions_start_nothing` loaded 100 file packages with the test-only manifest loader. A configured fixture registry and a recording HTTP transport counted requests during reload and five seconds of simulated time. | [Earlier Mac run](https://github.com/doancan/codeyard/issues/101#issuecomment-7000565296) counted processes and compilation. Repeat the instrumented run on Mac. |
| AC2 | `a_declared_file_is_read_and_another_is_denied` passed locally. | Repeat its `_over_ssh` counterpart. |
| AC3 | `writes_need_write_and_trust` and the SDK fix-line test passed. | Verify the message through the running guest. |
| AC4 | `three_crashes_in_a_minute_disable`, `only_processes_over_the_cap_are_named` and `the_first_call_asks_and_the_answer_holds_for_the_session` passed at unit level. | [PR #337 trial](https://github.com/doancan/codeyard/issues/101#issuecomment-7000601025) recorded 86 ms for another formatter. Rerun the real crash loop, two-second response and memory cap checks on Mac. |
| AC5 | Windows excludes the Unix process test. | The earlier Mac run passed `programs_come_from_run_and_never_from_the_workspace`. Repeat on the candidate. |

### [Phase 2 children](https://github.com/doancan/codeyard/issues/45#issuecomment-6500529438)

| Work | Issue state | Candidate coverage and gaps |
| --- | --- | --- |
| #97 spike, #98 API and protocol, #99 host | Closed | API tests ran. Reference-Mac activation, process memory and hostile fixture runs remain separate. |
| [#100 sandbox](https://github.com/doancan/codeyard/issues/100) | Open | Physical Windows approval is outstanding. [AppContainer](../crates/ext-proto/src/appcontainer.rs) remains gated. |
| #101 broker | Open | See AC1–AC5 above. |
| #102 network, #103 views, #104 contributions, #105 accounts | Closed | Local permission tests and example mocks cover selected paths. Running providers and live OAuth still need service trials. |
| #106 Rust SDK, #107 TypeScript SDK, #108 Inspector | Closed | Rust SDK tests and both TypeScript builds ran. Inspector recovery and hot reload need a running host. |

## API and delivery [#46](https://github.com/doancan/codeyard/issues/46)

The released WIT snapshot and additive compatibility checks in [ext-api](../crates/ext-api/src/compat_tests.rs)
passed. [Phase 3 children](https://github.com/doancan/codeyard/issues/46#issuecomment-6515092665)
#142–#145 (editor, SCM and pull request providers), #146 (native review) and #147 (API freeze)
are closed. The release walkthrough still needs running providers and a live review path.

For [#148](https://github.com/doancan/codeyard/issues/148), both TypeScript examples passed
`npm run check` and `npm test` with the local SDK. [Windows packaging fix](https://github.com/doancan/codeyard/commit/dbc30cb87bda744fd0fce87a3bfc6ba415cc9c72)
keeps the entry in the bundle and uses relative source paths. These are local release-tool outputs only.

| Example | Mock tests | Local cyx content digest |
| --- | ---: | --- |
| codeyard.gitlab 0.1.0 | 9 | `76735279f469d49eb34bb3735fe7f5d50836470dc18d5a801ac15c0e21cfc0f7` |
| codeyard.vercel-status 0.1.0 | 8 | `92f452c372a8e2cc3488c102a63e9edcaa66f0bb41499f93686f80680df7dada` |

The [trial findings](https://github.com/doancan/codeyard/issues/148#issuecomment-6534571051) link to fixes.
GitLab still uses a placeholder OAuth client ID. Record the actual staging digests after configuration,
clean-profile installation and Mac local/SSH trials including declined auth, revocation and disconnect.

For [#149](https://github.com/doancan/codeyard/issues/149), replaying `scripts/perf/compare.py` on the
archived [0.12.0](benchmarks/perf-0.12.0.json) and [0.12.1](benchmarks/perf-0.12.1.json) files produced
seven blocking failures. The [0.12.9 baseline](benchmarks/perf-0.12.9-baseline.json) and
[candidate](benchmarks/perf-0.12.9.json) passed the blocking comparison. Provider overhead p95 was
0.4 ms, hot reload 142.7 ms and completion frame 23.2 ms. Activation warned at 351.7 ms against
150 ms and compile samples were absent. These historical files cannot certify the current release.
The owner still needs to reconcile open and invitation-only code publishing before GA.

## Reproduce the Windows checks

PowerShell from the repository root. The selected app tests passed 84 cases. The other five packages
reported 239 passes and one ignored Linux serving test. Some tool-dependent cyx tests return early when
the Wasm target or exthost is absent. The two example packages above were built separately.

```powershell
$env:CODEYARD_QA_EXTENSIONS = '100'
cargo test --locked -p app --bin codeyard -- many_installed_code_extensions_start_nothing ext_access::tests:: market_tests:: ext_registry_tests:: ext_updates_tests:: i18n_tests:: ext_broker:: ext_runtime::tests::three_crashes_in_a_minute_disable ext_prompts:: ext_memory:: ext_programs:: --skip ssh
cargo test --locked -p codeyard-extension -p ext-api -p ext-core -p cyx -p yard
```
