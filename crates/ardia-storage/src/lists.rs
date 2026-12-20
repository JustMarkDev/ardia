use crate::error::Result;
use crate::layout::{GroupList, Layout, TabHome, WindowList};
use crate::snapshot::{Row, Table};
use crate::split_panes::{PaneEdit, without_tab};
use crate::store::{Tier, load_rows, put_row, row_of};
use rusqlite::{OptionalExtension, Transaction};

pub(crate) fn group_members(tx: &Transaction<'_>, group: &str) -> Result<Vec<String>> {
    let row = tx
        .prepare_cached("SELECT key, position, body FROM groups WHERE key = ?1")?
        .query_row([group], row_of(Table::Groups))
        .optional()?
        .transpose()?;
    Ok(row.map(|r| r.tab_ids()).unwrap_or_default())
}

pub(crate) struct Lists {
    windows: Vec<Row>,
    groups: Vec<Row>,
    tabs: Vec<Row>,
    pub(crate) layout: Layout<String>,
}

impl Lists {
    pub(crate) fn load(tx: &Transaction<'_>, homes: &[String]) -> Result<Lists> {
        let windows = load_rows(tx, Table::Windows, &Tier::All)?;
        let groups = load_rows(tx, Table::Groups, &Tier::All)?;
        let mut tabs = Vec::with_capacity(homes.len());
        {
            let mut stmt =
                tx.prepare_cached("SELECT key, position, body FROM tabs WHERE key = ?1")?;
            for id in homes {
                if let Some(row) = stmt.query_row([id], row_of(Table::Tabs)).optional()? {
                    tabs.push(row?);
                }
            }
        }
        let layout = Layout {
            windows: windows
                .iter()
                .map(|w| WindowList {
                    id: w.key.clone(),
                    tabs: w.tab_ids(),
                    active: w.active_tabs(),
                })
                .collect(),
            groups: groups
                .iter()
                .map(|g| GroupList {
                    id: g.key.clone(),
                    window: g.window_id().map(str::to_owned),
                    parent: g.parent_id().map(str::to_owned),
                    members: g.tab_ids(),
                })
                .collect(),
            tabs: tabs
                .iter()
                .map(|t| TabHome {
                    id: t.key.clone(),
                    window: t.window_id().map(str::to_owned),
                })
                .collect(),
        };
        Ok(Lists {
            windows,
            groups,
            tabs,
            layout,
        })
    }

    pub(crate) fn save(self, tx: &Transaction<'_>) -> Result<()> {
        for (mut row, list) in self.windows.into_iter().zip(&self.layout.windows) {
            let mut changed = false;
            if row.tab_ids() != list.tabs {
                row.set_tab_ids(&list.tabs);
                changed = true;
            }
            let forgotten: Vec<String> = row
                .active_tabs()
                .into_iter()
                .filter(|pair| !list.active.contains(pair))
                .map(|(profile, _)| profile)
                .collect();
            if !forgotten.is_empty() {
                row.forget_active_profiles(&forgotten);
                changed = true;
            }
            if changed {
                put_row(tx, Table::Windows, &row, false)?;
            }
        }
        for (mut row, list) in self.groups.into_iter().zip(&self.layout.groups) {
            let mut changed = false;
            if row.tab_ids() != list.members {
                row.set_tab_ids(&list.members);
                changed = true;
            }
            if let Some(window) = &list.window
                && row.window_id() != Some(window.as_str())
            {
                row.set_window_id(window);
                changed = true;
            }
            if list.parent.is_none() && row.parent_id().is_some() {
                row.clear_parent_id();
                changed = true;
            }
            if changed {
                put_row(tx, Table::Groups, &row, false)?;
            }
        }
        for mut row in self.tabs {
            let home = self.layout.tabs.iter().find(|home| home.id == row.key);
            if let Some(window) = home.and_then(|home| home.window.as_ref())
                && row.window_id() != Some(window.as_str())
            {
                row.set_window_id(window);
                put_row(tx, Table::Tabs, &row, false)?;
            }
        }
        Ok(())
    }
}

pub(crate) fn detach_from_splits(
    tx: &Transaction<'_>,
    tabs: &[String],
    keep_window: Option<&str>,
) -> Result<()> {
    for mut row in load_rows(tx, Table::Splits, &Tier::All)? {
        if keep_window.is_some() && row.window_id() == keep_window {
            continue;
        }
        let mut touched = false;
        let mut dissolved = false;
        for tab in tabs {
            match without_tab(&row.body, tab) {
                PaneEdit::Untouched => {}
                PaneEdit::Kept(body) => {
                    row.body = body;
                    touched = true;
                }
                PaneEdit::Dissolved => {
                    dissolved = true;
                    break;
                }
            }
        }
        if dissolved {
            tx.prepare_cached("DELETE FROM splits WHERE key = ?1")?
                .execute([&row.key])?;
        } else if touched {
            put_row(tx, Table::Splits, &row, false)?;
        }
    }
    Ok(())
}
