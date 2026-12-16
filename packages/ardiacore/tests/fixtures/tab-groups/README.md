# Check tab groups (#6833)

In a scratch Ardia profile, go to Settings → Profiles → Installed extensions →
More → Load Unpacked Extension… and select this directory. Start with one
regular, unpinned tab. Click the extension action once per row, checking the
sidebar after each click.

| Click | Expected result |
| --- | --- |
| 1 | A collapsed blue Agents group contains example.com. The original tab stays active. |
| 2 | The same group now contains example.com and example.org. |
| 3 | The group expands, turns red and reads Review. |
| 4 | The group moves ahead of the original tab. |
| 5 | example.com leaves the group. Review still contains example.org. |
| 6 | example.org closes and Review disappears. example.com stays open. |

With CLI control enabled, compare `ardia call tabs.list --json` and
`ardia call tabGroups.list --json` after each click. The group ID should stay
stable through click 5. Its `tabIds` should match the tabs whose `group` equals
that ID. Ungrouped tabs should report `group: null`.
