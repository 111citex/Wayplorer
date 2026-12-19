//! Drives from UDisks2 in the sidebar: the volumes that aren't mounted (a click mounts and opens
//! one), ejecting removable ones, hiding them, and formatting a removable drive, after asking
//! twice. Internal drives can never be formatted from here.

use super::*;
use crate::udisks::{self, Volume};

impl Explorer {
    /// Reads the volumes now and every three seconds, off the window's thread, and the mounted
    /// drives again when what's mounted changes.
    pub(super) fn watch_volumes(&mut self, cx: &mut Context<Self>) {
        self._volumes = cx.spawn(async move |this, cx| {
            loop {
                let volumes = cx
                    .background_executor()
                    .spawn(async { udisks::volumes().unwrap_or_default() })
                    .await;
                let going = this.update(cx, |this, cx| {
                    if this.volumes != volumes {
                        let mounted = |volumes: &[Volume]| -> Vec<Option<PathBuf>> {
                            volumes.iter().map(|volume| volume.mounted.clone()).collect()
                        };
                        let remount = mounted(&this.volumes) != mounted(&volumes);
                        this.volumes = volumes;
                        if remount {
                            this.read_drives(cx);
                        }
                        cx.notify();
                    }
                });
                if going.is_err() {
                    break;
                }
                cx.background_executor().timer(Duration::from_secs(3)).await;
            }
        });
    }

    pub(super) fn drive_hidden(&self, volume: &Volume) -> bool {
        self.settings.hidden_drives.iter().any(|hidden| hidden.id == volume.id())
    }

    /// The volume mounted at `path`, if UDisks2 knows of one.
    pub(super) fn volume_at(&self, path: &Path) -> Option<&Volume> {
        self.volumes.iter().find(|volume| volume.mounted.as_deref() == Some(path))
    }

    /// The volumes to list under the mounted drives: not mounted, and not hidden.
    pub(super) fn unmounted_volumes(&self) -> Vec<Volume> {
        self.volumes
            .iter()
            .filter(|volume| volume.mounted.is_none() && !self.drive_hidden(volume))
            .cloned()
            .collect()
    }

    /// Whether a mounted drive is hidden: only ones UDisks2 lists as removable can be.
    pub(super) fn mounted_hidden(&self, path: &Path) -> bool {
        self.volume_at(path).is_some_and(|volume| volume.removable && self.drive_hidden(volume))
    }

    /// Mounts a volume, then opens it.
    pub(super) fn mount_volume(&mut self, volume: Volume, window: &mut Window, cx: &mut Context<Self>) {
        self.message = Some(format!("Mounting {}…", volume.name).into());
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let object = volume.object.clone();
            let mounted = cx.background_executor().spawn(async move { udisks::mount(&object) }).await;
            this.update_in(cx, |this, window, cx| {
                match mounted {
                    Ok(path) => {
                        this.message = None;
                        this.read_drives(cx);
                        this.watch_volumes(cx);
                        this.go(path, window, cx);
                    }
                    Err(error) => {
                        this.message = Some(format!("Couldn't mount {}: {}", volume.name, plain(&error)).into())
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Unmounts and ejects a removable drive, leaving it first if it's shown.
    pub(super) fn eject_volume(&mut self, volume: Volume, window: &mut Window, cx: &mut Context<Self>) {
        if volume.mounted.as_ref().is_some_and(|at| self.path.starts_with(at)) {
            let home = std::env::home_dir().unwrap_or_else(|| PathBuf::from("/"));
            self.go(home, window, cx);
        }
        self.message = Some(format!("Ejecting {}…", volume.name).into());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let ejecting = volume.clone();
            let done = cx.background_executor().spawn(async move { udisks::eject(&ejecting) }).await;
            this.update(cx, |this, cx| {
                this.message = Some(match done {
                    Ok(()) => format!("{} can be removed now", volume.name).into(),
                    Err(error) => format!("Couldn't eject {}: {}", volume.name, plain(&error)).into(),
                });
                this.read_drives(cx);
                this.watch_volumes(cx);
            })
            .ok();
        })
        .detach();
    }

    /// Hides a drive from the sidebar; settings bring it back.
    pub(super) fn hide_volume(&mut self, volume: &Volume, cx: &mut Context<Self>) {
        if !self.drive_hidden(volume) {
            self.settings.hidden_drives.push(crate::settings::HiddenDrive {
                id: volume.id().to_string(),
                name: volume.name.clone(),
            });
            self.settings.save();
        }
        self.message = Some(format!("{} is hidden: settings can show it again", volume.name).into());
        cx.notify();
    }

    pub(super) fn unhide_volume(&mut self, id: &str, cx: &mut Context<Self>) {
        self.settings.hidden_drives.retain(|hidden| hidden.id != id);
        self.settings.save();
        cx.notify();
    }

    /// Formats a volume as the dialog said, off the window's thread.
    pub(super) fn format_now(&mut self, volume: Volume, kind: &'static str, label: String, zero: bool, cx: &mut Context<Self>) {
        if !volume.can_format() {
            return;
        }
        self.message = Some(format!("Formatting {}…", volume.name).into());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let formatting = volume.clone();
            let done = cx
                .background_executor()
                .spawn(async move { udisks::format(&formatting, kind, &label, zero) })
                .await;
            this.update(cx, |this, cx| {
                this.message = Some(match done {
                    Ok(()) => format!("{} is formatted and empty", volume.name).into(),
                    Err(error) => format!("Couldn't format {}: {}", volume.name, plain(&error)).into(),
                });
                this.read_drives(cx);
                this.watch_volumes(cx);
            })
            .ok();
        })
        .detach();
    }
}

/// A D-Bus error's own words, without its name.
fn plain(error: &zbus::Error) -> String {
    match error {
        zbus::Error::MethodError(_, Some(text), _) => {
            // UDisks2 puts the tool's own message last: "…: mkfs.exfat not found".
            text.rsplit(": ").next().unwrap_or(text).to_string()
        }
        other => other.to_string(),
    }
}

impl Explorer {
    /// What a drive's menu offers for it, from UDisks2: mounting it, ejecting a removable one,
    /// formatting a removable one (after asking), and hiding it.
    pub(super) fn volume_items(&self, volume: &Volume, this: &waykit::WeakEntity<Self>) -> Vec<MenuItem> {
        let item = |label: &'static str, run: Box<dyn Fn(&mut Self, &mut Window, &mut Context<Self>)>| {
            let this = this.clone();
            let run: std::rc::Rc<dyn Fn(&mut Self, &mut Window, &mut Context<Self>)> = run.into();
            super::menu::with_icon(label, MenuItem::new(label, move |window, cx| {
                let run = run.clone();
                this.update(cx, |this, cx| {
                    this.menu = None;
                    run(this, window, cx);
                    cx.notify();
                })
                .ok();
            }))
        };
        let mut items = Vec::new();
        if volume.mounted.is_none() {
            let mount = volume.clone();
            items.push(item("Mount and Open", Box::new(move |this, window, cx| this.mount_volume(mount.clone(), window, cx))));
        }
        if volume.removable {
            let eject = volume.clone();
            items.push(item("Eject", Box::new(move |this, window, cx| this.eject_volume(eject.clone(), window, cx))));
        }
        if volume.can_format() {
            let format = volume.clone();
            items.push(item("Format…", Box::new(move |this, window, cx| this.ask_format(format.clone(), window, cx))));
        }
        let hide = volume.clone();
        items.push(item("Hide", Box::new(move |this, _, cx| this.hide_volume(&hide, cx))));
        items
    }
}
