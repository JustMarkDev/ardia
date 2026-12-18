# Top tab strip spacing

The trailing controls share the centerline of the 42 pt strip. Each cell gives the gap above and below the control in points. A dash means the control is absent. The 8 pt horizontal inset starts after any reserved space for window controls.

| Profile | Downloads | Update | Profile gaps | Downloads gaps | Update gaps |
| --- | --- | --- | --- | --- | --- |
| Off | Off | Off | — | — | — |
| On | Off | Off | 6 / 6 | — | — |
| Off | On | Off | — | 6 / 6 | — |
| Off | Off | On | — | — | 7 / 7 |
| On | On | Off | 6 / 6 | 6 / 6 | — |
| On | Off | On | 6 / 6 | — | 7 / 7 |
| Off | On | On | — | 6 / 6 | 7 / 7 |
| On | On | On | 6 / 6 | 6 / 6 | 7 / 7 |

[The strip alignment test](../crates/ardia-ui/src/tests/update_button.rs) runs these eight combinations with macOS, Windows and Linux window controls, compact and regular toolbars, and frame values 0, 8 and 12. The 144 cases use GPUI platform simulation. They check presence and allow at most 1 pt of difference between the gaps for pixel rounding.

For a visual check, use two profiles and hover over a short name, then a long name. The label should stay centered as the hover background appears. Open Downloads and check that its pointer clears the rounded corner. Switch to the vertical sidebar and check the profile name beside the window controls, then enter full screen and resize the sidebar.
