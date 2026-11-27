use adw::prelude::*;use gtk::glib;use anyhow::{Context, Result, ensure};
use std::{path::PathBuf, fs, rc::Rc, io::Write};
use crate::{Ui, page, margins, button, note, scroll};
#[derive(Clone)]
pub struct Settings {
    pub java: String,
    pub memory: u32,
    pub client: String,
}
fn file() -> PathBuf { glib::user_config_dir().join("ludo/settings.ini") }
impl Settings {
    pub fn load() -> Self {
        let key = glib::KeyFile::new();
        let _ = key.load_from_file(file(), glib::KeyFileFlags::NONE);
        Self {
            java: std::env::var("LUDO_JAVA").ok().or_else(||
                        key.string("Java",
                                    "Executable").ok().map(String::from)).unwrap_or("java".into()),
            memory: key.integer("Java",
                            "Memory").unwrap_or(2048).clamp(512, 65536) as u32,
            client: [
                std::env::var("LUDO_CLIENT_ID").ok(),
                key.string("Microsoft", "ClientId").ok().map(String::from),
                option_env!("LUDO_CLIENT_ID").map(str::to_owned),
            ]
            .into_iter()
            .flatten()
            .map(|id| id.trim().to_owned())
            .find(|id| !id.is_empty())
            .unwrap_or_else(|| "3e6b39d0-20b3-4516-8e00-8488a6552988".into()),
        }
    }
    fn save(&self) -> Result<()> {
        ensure!(!self.java.trim().is_empty(),"Informe o executável Java");
        let key = glib::KeyFile::new();
        key.set_string("Java", "Executable", &self.java);
        key.set_integer("Java", "Memory", self.memory as i32);
        key.set_string("Microsoft", "ClientId", &self.client);
        let path = file();
        let dir =
            path.parent().context("Pasta de configurações inválida")?;
        fs::create_dir_all(dir)?;
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        tmp.write_all(key.to_data().as_bytes())?;
        tmp.persist(path)?;
        Ok(())
    }
}
pub fn show(ui: &Rc<Ui>) {
    let s = Settings::load();
    let body = gtk::Box::new(gtk::Orientation::Vertical, 20);
    margins(&body, 16);
    let group = adw::PreferencesGroup::builder().title("Java").build();
    let java =
        adw::EntryRow::builder().title("Executável").text(&s.java).build();
    let memory = adw::SpinRow::with_range(512., 65536., 256.);
    memory.set_title("Memória máxima (MiB)");
    memory.set_value(s.memory as f64);
    group.add(&java);
    group.add(&memory);
    body.append(&group);
    let existing=glib::KeyFile::new();
    let _=existing.load_from_file(file(),glib::KeyFileFlags::NONE);
    let saved_client=existing.string("Microsoft","ClientId").ok().map(String::from).unwrap_or_default();
    let u = ui.clone();
    let save =
        button("Salvar",
            move ||
                {
                    let s =
                        Settings {
                            java: java.text().trim().into(),
                            memory: memory.value() as u32,
                            client: saved_client.clone(),
                        };
                    match s.save() {
                        Ok(()) => { u.nav.pop(); note(&u, "Preferências salvas") }
                        Err(e) => note(&u, e.to_string()),
                    }
                });
    save.add_css_class("suggested-action");
    save.set_halign(gtk::Align::End);
    body.append(&save);
    ui.nav.push(&page("Preferências", &scroll(&body), None))
}
