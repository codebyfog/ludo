use adw::prelude::*;use gtk::gio;use anyhow::{Result, Context, ensure};
use std::{
    fs, path::{Path, PathBuf},
    rc::Rc,
};
use crate::{Ui, Instance, button, margins, note, page, scroll, title_row};

pub fn mods_path(i: &Instance) -> PathBuf {
    let minecraft = i.path.join("minecraft");
    (if minecraft.is_dir() {
                minecraft
            } else { i.path.join(".minecraft") }).join("mods")
}
fn set_enabled(path: &Path, enabled: bool) -> Result<()> {
    let name =
        path.file_name().and_then(|v| v.to_str()).context("Nome inválido")?;
    let target =
        if enabled {
            name.strip_suffix(".disabled").context("Mod já ativo")?.into()
        } else { format!("{name}.disabled") };
    // GIO refuses collisions without OVERWRITE.
    gio::File::for_path(path).move_(&gio::File::for_path(path.with_file_name(target)),
            gio::FileCopyFlags::NONE, None::<&gio::Cancellable>, None)?;
    Ok(())
}
pub fn import(src: &Path, dir: &Path) -> Result<()> {
    ensure!(src.extension().is_some_and(|v|v.eq_ignore_ascii_case("jar")),"Selecione um arquivo JAR");
    fs::create_dir_all(dir)?;
    let target = dir.join(src.file_name().context("Arquivo sem nome")?);
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    std::io::copy(&mut fs::File::open(src)?, tmp.as_file_mut())?;
    tmp.persist_noclobber(target)?;
    Ok(())
}
fn fill(ui: &Rc<Ui>, group: &gtk::Box, dir: &Path) {
    while let Some(c) = group.first_child() { group.remove(&c) }
    let entries =
        match fs::read_dir(dir) {
            Ok(files) => files.collect::<std::io::Result<Vec<_>>>(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(vec![]),
            Err(e) => Err(e),
        };
    let mut files =
        match entries {
            Ok(v) => v,
            Err(e) => { note(ui, e.to_string()); return }
        };
    files.sort_by_key(|e| e.file_name());
    let list = adw::PreferencesGroup::new();
    let mut count = 0;
    for f in files {
        let name = f.file_name().to_string_lossy().into_owned();
        let bare = name.strip_suffix(".disabled").unwrap_or(&name);
        if !bare.to_ascii_lowercase().ends_with(".jar") || !f.path().is_file()
            {
            continue
        }
        let active = bare == name;
        let row =
            adw::SwitchRow::builder().title(bare).use_markup(false).active(active).build();
        let weak = Rc::downgrade(ui);
        let p = f.path();
        let group = group.downgrade();
        let dir = dir.to_owned();
        row.connect_active_notify(move |r|
                {
                    let Some(ui) = weak.upgrade() else { return };
                    if ui.busy.get() {
                        note(&ui, "Aguarde o jogo encerrar para alterar os mods.")
                    } else if let Err(e) = set_enabled(&p, r.is_active()) {
                        note(&ui, e.to_string())
                    }
                    if let Some(group) = group.upgrade() {
                        fill(&ui, &group, &dir)
                    }
                });
        list.add(&row);
        count += 1;
    }
    if count == 0 {
        group.append(&adw::StatusPage::builder().icon_name("application-x-addon-symbolic").title("Nenhum mod").description("Adicione arquivos JAR compatíveis com o carregador da instância.").build())
    } else { group.append(&list) }
}
pub fn show(ui: &Rc<Ui>, i: &Instance) {
    let dir = mods_path(i);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 16);
    margins(&body, 16);
    let rows = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let u = ui.clone();
    let group = rows.clone();
    let dest = dir.clone();
    let add =
        button("Adicionar mod…",
            move ||
                {
                    if u.busy.get() {
                        note(&u, "Aguarde a operação atual terminar.");
                        return
                    }
                    let d =
                        gtk::FileChooserNative::new(Some("Adicionar mod"),
                            Some(&u.win), gtk::FileChooserAction::Open,
                            Some("Adicionar"), Some("Cancelar"));
                    let filter = gtk::FileFilter::new();
                    filter.add_pattern("*.jar");
                    filter.set_name(Some("Mod Java"));
                    d.add_filter(&filter);
                    let u = u.clone();
                    let group = group.clone();
                    let dest = dest.clone();
                    crate::choose_path(d, move |src| {
                        match import(&src, &dest) {
                            Ok(()) => fill(&u, &group, &dest),
                            Err(e) => note(&u, e.to_string()),
                        }
                    });
                });
    add.set_halign(gtk::Align::End);
    let u=ui.clone();let instance=i.clone();
    let discover=button("Explorar mods",move||crate::catalog::show(&u,crate::catalog::Target::Mods(instance.clone())));
    discover.add_css_class("suggested-action");body.append(&discover);
    body.append(&add);
    body.append(&rows);
    fill(ui, &rows, &dir);
    let p=page("Mods",&scroll(&body),None);
    let weak=Rc::downgrade(ui);
    p.connect_shown(move|_|if let Some(u)=weak.upgrade(){fill(&u,&rows,&dir)});
    ui.nav.push(&p)
}
pub fn link(ui: &Rc<Ui>, i: &Instance) -> adw::ActionRow {
    let row = title_row("Mods", "Gerenciar arquivos JAR");
    row.set_activatable(true);
    row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    let u = ui.clone();
    let i = i.clone();
    row.connect_activated(move |_| show(&u, &i));
    row
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn collision_preserves_both_files() -> Result<()> {
        let d = tempfile::tempdir()?;
        let src = d.path().join("mod.jar");
        fs::write(&src, b"one")?;
        let dir = d.path().join("mods");
        import(&src, &dir)?;
        fs::write(&src, b"two")?;
        assert!(import(&src,&dir).is_err());
        let installed = dir.join("mod.jar");
        set_enabled(&installed, false)?;
        import(&src, &dir)?;
        assert!(set_enabled(&dir.join("mod.jar.disabled"),true).is_err());
        assert_eq!(fs::read(installed)?,b"two");
        assert_eq!(fs::read(dir.join("mod.jar.disabled"))?,b"one");
        Ok(())
    }
}
