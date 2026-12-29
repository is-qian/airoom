# Link a hardware design to BMAD

**English** · [简体中文](bmad-hardware_zh.md) · [User guide](guide.md)

## Start with a read-only review

1. Enable Hardware Design on the host running the workspace. Set up KiCad and the runtimes required by the checks you plan to use. Put an existing KiCad project in the group’s worktree.
2. Open **BMAD → Review** in a group. Enter the goal and acceptance criteria, then select **Link hardware design**. Choose the main project and check the relative path and revision. Select only the required checks. ERC and DRC start selected. Clear DRC for a schematic-only review.
3. For firmware checks, select **CubeMX** and import an `.ioc` file of up to 256 KiB. The importer keeps MCU identifiers, package, pin signals and labels. Check the reference designator. To require a signal, enter a schematic net such as `TX485`, enter the expected function such as `USART2_TX`, then click **Add**. Reimport the snapshot after changing the firmware configuration.
4. Choose a team focus and match a reviewer by skills, or select a group member yourself. Check the provider and file permissions. Create the task, then click **Start**.
5. Expand **Design history and verification** for checks, locations and raw evidence. A review delivers a report. You can accept the report while the findings remain open.

The task card format is unchanged. Private planning messages, task descriptions, skill preferences and cross-group handoffs cannot link a project or grant tool access.

## Skills and assignments

Expand **Extension skills** in employee settings. Use automatic matching by base skill, or explicitly include or exclude a skill. Preferences stay in the employee’s skill list. Disabling or removing the plugin hides its contributions and preserves preferences, built-in skills and history. Installation creates no employees.

- System architects can plan hardware requirements, interfaces, assignments, acceptance and delivery. Linked tasks load planning instructions by stage. The schematic, PCB, mechanical, firmware and manufacturing team presets only affect recommendations.
- The developer must be distinct from both the tester and reviewer. Optional planning access enables plugin queries during analysis, design and custom specialist stages. Operational skills require the associated tool.
- Ordinary tasks retain their existing workflows. With the extension off, the new-task form hides the hardware option. Older tasks need no migration. To continue a linked task, restore the plugin and verify the version, or explicitly unlink it in a new task revision.
- Linked tasks support tool-capable OpenAI-compatible APIs, Codex CLI and Claude CLI. Build, test and review require file access. Mock and Antigravity cannot run linked tasks. These tasks use host-controlled tools and omit extra CLI arguments. Codex uses a read-only sandbox. Claude needs a package with scoped MCP support for direct queries and previews. Older packages only provide the host’s verification summary to Claude.

Team matching excludes providers and file permissions that do not support a stage. The host rechecks assignments on creation, edit and execution. If you deselect a check, restore it or choose **Remove input** beside the unused parameter. Removing `firmware` after deselecting CubeMX keeps shared supply inputs.

## Preview and save a copy

For Feature and Quick fix, opt into Build previews to propose schematic or PCB changes. With this option off, the assignment is limited to analysis. The developer works on a disposable copy. After approving the approach, choose **Preview changes**, inspect the drawings, plan and checks, then choose **Approve copy and bind new revision** or request changes.

The source stays intact. After saving, start the remaining stages on the new copy. Test and review independently rerun the required checks. Blocking findings return to Build within the task’s rework limit. Earlier rounds remain available for reference. Missing, skipped, failed or incomplete checks prevent acceptance of a design. Unselected checks may still have findings.

Design approval, manufacturing export, serial access and physical device operations are independent. Linked tasks do not export manufacturing packages, write firmware or flash boards. Serial access still requires the Serial extension, employee and stage permissions, and an API or Codex provider. Opening a port, writing data and changing control lines each require approval. Matching the team again clears serial grants.

## Coverage and inputs

| Required checks | Prerequisites |
| --- | --- |
| ERC, DRC, Gerber | Schematic, PCB and the relevant runtimes. Gerber checks a fresh temporary export |
| Batch, Placement, DFM, MPN | Saved manufacturing batch, placement file, factory configuration or stock snapshot. Batch cannot be combined with saving a new copy |
| Evidence, G431, USB-C | Component documentation, applicable device and port. Missing evidence remains unverified |
| Power, I2C, MOSFET | Confirmed `power`, `i2c` and `mosfet` inputs. Hardware v1.2.2 allows I2C and MOSFET to use shared `power` voltages. The full board power audit is required only when Power is selected |
| CubeMX | A `firmware` reference, pin snapshot and optional expected signal mapping |
| Simulation | A `simulation` net, voltage limits and a schematic-based DC plan. Every sweep sample must be in range |
| Assembly | A PCB-linked SolidCraft plan in `assembly`. Check STEP coverage and interference. Sampled motion alone leaves coverage unverified |

**Placement with copy approval.** On a compatible host with Hardware v1.2.2, selecting Placement with Build previews regenerates and verifies `placement.csv` from the edited PCB during preview. Review the file digest before approving. The host checks the saved revision and independently verifies the copy. The source and its placement file stay intact. If the installed package cannot rebuild the file, upgrade or check placement in a separate task.

The v1.2.1 hardware package exposes only the three basic checks in the first row. Additional coverage depends on the installed package’s signed declarations and the checks actually returned. API version and call success alone cannot establish coverage.

Review input JSON is limited to 64 KiB and a full verification report to 512 KiB. The task stores inputs, relative paths, reports and approvals. Selected data is shared with the configured model. Omit credentials and unrelated information. Check actual net names, components and operating conditions before adapting the following example.

```json
{
  "simulation": {
    "net": "/LED_A",
    "minV": 2.4,
    "maxV": 2.6,
    "plan": {
      "models": {"R1": ["R", ["1", "2"], 1000], "R2": ["R", ["1", "2"], 1000]},
      "ground": "GND",
      "sources": [["V", "/VIN", "GND", 5]],
      "vary": 1,
      "sweep": [0.5, 1, 2]
    }
  }
}
```

In the two-resistor divider fixture, two of the three sweep points fall outside the range. Verification rejects best-fit `target` selection, standalone part lists, transient analysis and custom probes.

## Changes and recovery

- After changing the design, worktree, selected manufacturing batch or plugin build, edit the task, rebind the baseline and reconfirm inputs. Earlier reports and delivery records remain visible.
- Disabling the plugin blocks dependent queries and subsequent stages. Restore the same package and retry. Generate another preview after expiration, restart or re-enabling the plugin.
- Steady-state estimates, pin snapshots and STEP checks each have limited coverage. Verify real board measurements, firmware behavior and manufacturing readiness separately.

## Developer verification

Run `cargo test -p airoom-core -p airoom-server` for the base regression suite. The [integration tests](../crates/airoom-core/tests/bmad_extensions.rs) use temporary workspaces and simulated model providers with a real signed plugin.

Set `AIROOM_TEST_PLUGIN_DIR` to a signed catalog directory containing the `hardware` subdirectory, trusted by the test build. Set `AIROOM_BMAD_FIXTURE` to the test project folder with `G431Control.kicad_pro`, schematic, PCB and drill files under `fab`. Set `AIROOM_BMAD_RAIL_FIXTURES` to a directory containing `i2c/schematic/design` and `i2c/plan.json` for the I²C example, plus `fet/work/design` and `fet/plan.json` for the MOSFET example. The full suite requires the updated plugin, KiCad, Backplane, ngspice, SolidCraft and access to the actual STEP library. Use isolated test builds and leave production trust settings intact.

```sh
cargo test -p airoom-core --test bmad_extensions -- --ignored
```

The suite compares ordinary requests in three workflows across absent, enabled, disabled and uninstalled states. It exercises source and batch changes, expired previews, independent checks after approval, failed DC sweeps, and denied calls from Codex and Claude. With the older package, run only the installation-state comparison and the revision-bound review.
