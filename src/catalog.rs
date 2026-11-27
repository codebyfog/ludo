#[path = "project.rs"]
mod project;
use crate::{
    Ui, Instance, net, library, modpack, mods, page, scroll, title_row, note,
    margins,
};
use adw::prelude::*;
use gtk::{gio, glib};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{cell::Cell, fs, io::Write, path::Path, process::Stdio, rc::Rc};

const PAGE: usize = 20;
const MR: &str = "https://api.modrinth.com/v2";
const CF: &str = "https://api.curseforge.com/v1";

#[derive(Clone, Copy, PartialEq)]
pub enum Source { Modrinth, CurseForge, }

#[derive(Clone)]
pub enum Target { Packs, Mods(Instance), }
impl Target {
    fn filters(&self) -> (Option<&str>, Option<&str>) {
        match self {
            Self::Packs => (None, None),
            Self::Mods(i) => (Some(&i.version), i.loader.as_deref()),
        }
    }
    fn packs(&self) -> bool { matches!(self, Self::Packs) }
}

struct Project {
    id: String,
    name: String,
    description: String,
    icon: Option<String>,
}
#[derive(Clone)]
struct Release {
    name: String,
    url: Option<String>,
    filename: String,
    sha: String,
}

fn encode(text: &str) -> String {
    glib::uri_escape_string(text, None::<&str>, false).to_string()
}
pub fn cf_key() -> Option<String> {
    std::env::var("LUDO_CURSEFORGE_API_KEY").ok().filter(|k|
                !k.trim().is_empty()).or_else(||
            option_env!("LUDO_CURSEFORGE_API_KEY").filter(|k|
                        !k.is_empty()).map(str::to_owned))
}
fn cf_data(path: &str) -> Result<Value> {
    let key =
        cf_key().context("Esta edição não inclui uma chave CurseForge. Configure LUDO_CURSEFORGE_API_KEY e reabra o Ludo.")?;
    ensure!(!key.chars().any(char::is_control),"Chave CurseForge inválida");
    let mut p =
        net::curl().args(["--fail", "--header", "@-",
                                    &format!("{CF}{path}")]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
    writeln!(p.stdin.take().unwrap(),"x-api-key: {key}")?;
    let out = p.wait_with_output()?;
    ensure!(out.status.success(),"CurseForge indisponível. Verifique a conexão e a chave da distribuição.");
    Ok(serde_json::from_slice(&out.stdout)?)
}
fn loader_code(loader: &str) -> Option<u8> {
    match loader {
        "forge" => Some(1),
        "fabric" => Some(4),
        "quilt" => Some(5),
        "neoforge" => Some(6),
        _ => None,
    }
}
fn search_path(source: Source, target: &Target, q: &str, offset: usize)
    -> String {
    let (version, loader) = target.filters();
    match source {
        Source::Modrinth => {
            let mut facets =
                vec![vec![format!("project_type:{}",if
                    target.packs(){"modpack"}else{"mod"})]];
            if let Some(v) = version {
                facets.push(vec![format!("versions:{v}")]);
            }
            if let Some(l) = loader {
                facets.push(vec![format!("categories:{l}")]);
            }
            format!("/search?query={}&facets={}&index=downloads&limit={PAGE}&offset={offset}",encode(q),encode(&json!(facets).to_string()))
        }
        Source::CurseForge => {
            let mut path =
                format!("/mods/search?gameId=432&classId={}&searchFilter={}&index={offset}&pageSize={PAGE}&sortField=6&sortOrder=desc",if
                    target.packs(){4471}else{6},encode(q));
            if let Some(v) = version {
                path += &format!("&gameVersion={}",encode(v));
            }
            if let Some(l) = loader.and_then(loader_code) {
                path += &format!("&modLoaderType={l}");
            }
            path
        }
    }
}
fn search(source: Source, target: &Target, q: &str, offset: usize)
    -> Result<(Vec<Project>, bool)> {
    let path = search_path(source, target, q, offset);
    let (items, total) =
        match source {
            Source::Modrinth => {
                let v = net::json(&format!("{MR}{path}"))?;
                (v["hits"].as_array().context("Resposta Modrinth inválida")?.clone(),
                    v["total_hits"].as_u64())
            }
            Source::CurseForge => {
                let v = cf_data(&path)?;
                (v["data"].as_array().context("Resposta CurseForge inválida")?.clone(),
                    v["pagination"]["totalCount"].as_u64())
            }
        };
    let next =
        !items.is_empty() &&
            total.map_or(items.len() == PAGE,
                |n| (offset + items.len()) < n as usize);
    let rows =
        items.iter().map(|v| -> Result<Project>
                        {
                            let (id, name, summary) =
                                match source {
                                    Source::Modrinth =>
                                        (net::field(v, "project_id")?.to_owned(), "title",
                                            "description"),
                                    Source::CurseForge =>
                                        (v["id"].as_u64().context("Projeto sem ID")?.to_string(),
                                            "name", "summary"),
                                };
                            ensure!(library::safe_id(&id),"Identificador de projeto inválido");
                            let icon=match source {
                                Source::Modrinth=>v["icon_url"].as_str(),
                                Source::CurseForge=>v["logo"]["thumbnailUrl"].as_str()
                            }.map(str::to_owned);
                            Ok(Project {
                                    id,
                                    name: net::field(v, name)?.into(),
                                    description: v[summary].as_str().unwrap_or("").into(),
                                    icon,
                                })
                        }).collect::<Result<Vec<_>>>()?;
    Ok((rows, next))
}
fn releases(source: Source, id: &str, target: &Target)
    -> Result<Vec<Release>> {
    let (version, loader) = target.filters();
    let mut rows = vec![];
    match source {
        Source::Modrinth => {
            let mut path =
                format!("{MR}/project/{id}/version?include_changelog=false");
            for (key, val) in
                [("game_versions", version), ("loaders", loader)] {
                if let Some(s) = val {
                    path +=
                        &format!("&{key}={}",encode(&json!([s]).to_string()));
                }
            }
            let v = net::json(&path)?;
            for release in
                v.as_array().context("Versões Modrinth inválidas")? {
                let files =
                    release["files"].as_array().context("Arquivos ausentes")?;
                let ext = if target.packs() { ".mrpack" } else { ".jar" };
                let mut matches =
                    files.iter().filter(|f|
                            f["filename"].as_str().is_some_and(|s| s.ends_with(ext)));
                if let Some(f) =
                        matches.clone().find(|f|
                                    f["primary"] == true).or_else(|| matches.next()) {
                    rows.push(Release {
                            name: net::field(release, "version_number")?.into(),
                            url: Some(net::field(f, "url")?.into()),
                            filename: net::field(f, "filename")?.into(),
                            sha: net::field(&f["hashes"], "sha1")?.into(),
                        });
                }
            }
        }
        Source::CurseForge => {
            let mut base = format!("/mods/{id}/files?pageSize=50");
            if let Some(v) = version {
                base += &format!("&gameVersion={}",encode(v));
            }
            if let Some(l) = loader.and_then(loader_code) {
                base += &format!("&modLoaderType={l}");
            }
            let mut offset = 0;
            loop {
                let v = cf_data(&format!("{base}&index={offset}"))?;
                let files =
                    v["data"].as_array().context("Arquivos CurseForge inválidos")?;
                for f in files {
                    let filename = net::field(f, "fileName")?;
                    if !filename.to_ascii_lowercase().ends_with(if target.packs()
                                    {
                                    ".zip"
                                } else { ".jar" }) {
                        continue
                    }
                    let sha =
                        f["hashes"].as_array().and_then(|h|
                                    h.iter().find(|h|
                                            h["algo"] == 1)).and_then(|h| h["value"].as_str());
                    rows.push(Release {
                            name: net::field(f, "displayName")?.into(),
                            url: f["downloadUrl"].as_str().filter(|_|
                                        sha.is_some()).map(str::to_owned),
                            filename: filename.into(),
                            sha: sha.unwrap_or("").to_lowercase(),
                        });
                }
                offset += files.len();
                if files.len() < 50 ||
                            offset >=
                                v["pagination"]["totalCount"].as_u64().unwrap_or(0) as usize
                        || offset >= 10000 {
                    break
                }
            }
        }
    }
    Ok(rows)
}

fn install(source: Source, r: &Release, target: &Target, root: &Path,
    status: impl Fn(String)) -> Result<()> {
    let dir = tempfile::tempdir()?;
    let name = Path::new(&r.filename);
    ensure!(name.file_name().is_some_and(|n|n==name.as_os_str()),"Nome de arquivo inválido");
    let file = dir.path().join(name);
    status(format!("Baixando {}…",r.filename));
    net::fetch(r.url.as_deref().context("Download indisponível")?, &r.sha,
            &file)?;
    match target {
        Target::Mods(i) => mods::import(&file, &mods::mods_path(i))?,
        Target::Packs if source == Source::Modrinth => {
            modpack::install(&file, root, status)?;
        }
        Target::Packs => { install_cf(&file, root, status)?; }
    }
    Ok(())
}

pub fn install_cf(file: &Path, root: &Path, status: impl Fn(String))
    -> Result<()> {
    use std::io::{Read, Write};
    let mut archive = zip::ZipArchive::new(fs::File::open(file)?)?;
    let manifest: Value =
        {
            let entry = archive.by_name("manifest.json")?;
            ensure!(entry.size()<=16*1024*1024,"Manifesto grande demais");
            serde_json::from_reader(entry)?
        };
    ensure!(manifest["manifestType"]=="minecraftModpack" &&
    manifest["manifestVersion"]==1,"Formato CurseForge incompatível");
    let mut deps =
        json!({"minecraft":net::field(&manifest["minecraft"],"version")?});
    for loader in
        manifest["minecraft"]["modLoaders"].as_array().context("Carregador ausente")?
        {
        let (kind, version) =
            net::field(loader,
                                "id")?.split_once('-').context("Carregador inválido")?;
        let k =
            match kind {
                "fabric" => "fabric-loader",
                _ =>
                    bail!("O pacote usa {kind}. Esta edição executa vanilla e Fabric."),
            };
        deps[k] = json!(version);
    }
    let stage = tempfile::tempdir()?;
    let converted = stage.path().join("pack.mrpack");
    let mut zip = zip::ZipWriter::new(fs::File::create(&converted)?);
    let opt =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    zip.start_file("modrinth.index.json", opt)?;
    serde_json::to_writer(&mut zip,
            &json!({"formatVersion":1,"game":"minecraft","name":net::field(&manifest,"name")?,"dependencies":deps,"files":[]}))?;
    let mut names = std::collections::HashSet::new();
    let files =
        manifest["files"].as_array().context("Lista de mods ausente")?;
    for (n, entry) in files.iter().enumerate() {
        if entry["required"] == false { continue }
        let project =
            entry["projectID"].as_u64().context("Projeto inválido")?;
        let id = entry["fileID"].as_u64().context("Arquivo inválido")?;
        status(format!("Modpack CurseForge · {} de {}",n+1,files.len()));
        let result = cf_data(&format!("/mods/{project}/files/{id}"))?;
        let f = &result["data"];
        let name = net::field(f, "fileName")?;
        ensure!(Path::new(name).file_name().is_some_and(|p|p==name) &&
        name.ends_with(".jar"),"Tipo de arquivo de modpack incompatível: {name}");
        ensure!(names.insert(name.to_owned()),"Mod duplicado: {name}");
        let url =
            f["downloadUrl"].as_str().with_context(||
                        format!("Distribuição externa desativada para {name}"))?;
        let sha =
            f["hashes"].as_array().and_then(|h|
                                h.iter().find(|h|
                                        h["algo"] ==
                                            1)).and_then(|h|
                            h["value"].as_str()).context("SHA-1 ausente")?;
        let tmp = stage.path().join("download");
        net::fetch(url, &sha.to_lowercase(), &tmp)?;
        zip.start_file(format!("overrides/mods/{name}"), opt)?;
        std::io::copy(&mut fs::File::open(tmp)?, &mut zip)?;
    }
    let prefix =
        format!("{}/",manifest["overrides"].as_str().unwrap_or("overrides"));
    let mut total = 0u64;
    for n in 0..archive.len() {
        let mut f = archive.by_index(n)?;
        if f.is_dir() { continue }
        let Some(rel) = f.name().strip_prefix(&prefix) else { continue };
        net::relative(stage.path(), rel)?;
        ensure!(!f.is_symlink()&&!rel.contains('\\'),"Arquivo inválido no pacote");
        total = total.checked_add(f.size()).context("Tamanho inválido")?;
        ensure!(total<=4*1024*1024*1024,"Pacote muito grande");
        zip.start_file(format!("client-overrides/{rel}"), opt)?;
        let size = f.size();
        ensure!(std::io::copy(&mut (&mut f).take(size+1),&mut
        zip)?==size,"Tamanho inválido");
    }
    zip.flush()?;
    zip.finish()?;
    modpack::install(&converted, root, status)?;
    Ok(())
}

async fn select(ui: Rc<Ui>, source: Source, target: Target,
    project: Rc<Project>) {
    let id = project.id.clone();
    let t = target.clone();
    let versions =
        match gio::spawn_blocking(move || releases(source, &id, &t)).await {
            Ok(Ok(v)) => v,
            Ok(Err(e)) => { note(&ui, e.to_string()); return }
            Err(_) => { note(&ui, "Consulta interrompida"); return }
        };
    if versions.is_empty() {
        note(&ui, "Nenhuma versão compatível disponível.");
        return
    }
    let labels: Vec<_> = versions.iter().map(|v| v.name.as_str()).collect();
    let picker = gtk::DropDown::from_strings(&labels);
    picker.set_enable_search(true);
    let dialog =
        adw::AlertDialog::builder().heading(&project.name).body(if target.packs()
                        {
                        "Escolha a versão para instalar. O Ludo executa modpacks vanilla e Fabric."
                    } else {
                        "Escolha a versão para instalar. Mods exigidos por este projeto precisam ser adicionados separadamente."
                    }).extra_child(&picker).build();
    dialog.add_response("close", "Cancelar");

    dialog.add_response("install", "Instalar");
    dialog.set_response_appearance("install",
        adw::ResponseAppearance::Suggested);
    dialog.set_close_response("close");
    let response = dialog.choose_future(Some(&ui.win)).await;

    if response != "install" { return }
    let Some(r) =
        versions.get(picker.selected() as usize).cloned() else { return };
    if r.url.is_none() {
        note(&ui,
            "Este arquivo está disponível apenas na página do projeto.");

        return
    }
    if ui.busy.get() {
        note(&ui, "Aguarde a operação atual terminar.");
        return
    }
    let root = ui.local.clone();
    if target.packs() { *ui.root.borrow_mut() = root.clone(); }
    crate::work(&ui,
        move |tx|
            {
                install(source, &r, &target, &root,
                        |s| { let _ = tx.send(crate::Event::Status(s)); })?;
                let _ = tx.send(crate::Event::Installed(r.filename));
                Ok(None)
            });
}

struct Browser {
    ui: Rc<Ui>,
    target: Target,
    source: gtk::DropDown,
    query: gtk::SearchEntry,
    results: gtk::Box,
    previous: gtk::Button,
    next: gtk::Button,
    offset: Cell<usize>,
    epoch: Cell<u64>,
}
impl Browser {
    fn load(self: &Rc<Self>, offset: usize) {
        self.offset.set(offset);
        let epoch = self.epoch.get() + 1;
        self.epoch.set(epoch);
        while let Some(w) = self.results.first_child() {
            self.results.remove(&w)
        }
        self.previous.set_sensitive(offset > 0);
        self.next.set_sensitive(false);
        let source =
            if self.source.selected() == 0 {
                Source::Modrinth
            } else { Source::CurseForge };
        let query = self.query.text().to_string();
        if source == Source::CurseForge && cf_key().is_none() {
            let state =
                adw::StatusPage::builder().icon_name("system-search-symbolic").title("Explorar CurseForge").description("Esta distribuição ainda não inclui a credencial do Ludo para o CurseForge. O catálogo Modrinth está disponível.").build();
            self.results.append(&state);
            return
        }
        let spin = gtk::Spinner::new();
        spin.start();
        self.results.append(&spin);
        let target = self.target.clone();
        let weak = Rc::downgrade(self);
        glib::MainContext::default().spawn_local(async move
                {
                let found =
                    gio::spawn_blocking(move ||
                                search(source, &target, &query, offset)).await;
                let Some(view) = weak.upgrade() else { return };
                if view.epoch.get() != epoch { return }
                view.results.remove(&spin);
                let (projects, more) =
                    match found {
                        Ok(Ok(v)) => v,
                        other => {
                            let msg =
                                match other {
                                    Ok(Err(e)) => e.to_string(),
                                    _ => "Consulta interrompida".into(),
                                };
                            let state =
                                adw::StatusPage::builder().title("Não foi possível carregar o catálogo").description(msg).build();
                            let weak = Rc::downgrade(&view);
                            let b =
                                crate::button("Tentar novamente",
                                    move || if let Some(v) = weak.upgrade() { v.load(offset) });
                            b.set_halign(gtk::Align::Center);
                            state.set_child(Some(&b));
                            view.results.append(&state);
                            return
                        }
                    };
                view.next.set_sensitive(more);
                if projects.is_empty() {
                    view.results.append(&adw::StatusPage::builder().title("Nenhum projeto encontrado").description("Experimente outro termo de pesquisa.").build());
                    return
                }
                let group = adw::PreferencesGroup::new();
                for p in projects {
                    let p = Rc::new(p);
                    let row = title_row(&p.name, &p.description);
                    let logo=project::thumbnail(p.icon.as_deref(),48);
                    row.add_prefix(&logo);
                    row.set_subtitle_lines(2);
                    row.set_activatable(true);
                    row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
                    let ui = view.ui.clone();
                    let target = view.target.clone();
                    row.connect_activated(move |_|project::show(&ui,source,&target,p.clone()));
                    group.add(&row)
                }
                view.results.append(&group)
            });
    }
}
pub fn show(ui: &Rc<Ui>, target: Target) {
    let body = gtk::Box::new(gtk::Orientation::Vertical, 12);
    margins(&body, 16);
    let source = gtk::DropDown::from_strings(&["Modrinth", "CurseForge"]);
    let query =
        gtk::SearchEntry::builder().placeholder_text("Pesquisar projetos").build();
    body.append(&source);
    body.append(&query);
    let results = gtk::Box::new(gtk::Orientation::Vertical, 0);
    body.append(&results);
    let nav = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    nav.set_halign(gtk::Align::Center);
    let prev = gtk::Button::with_label("Anterior");
    let next = gtk::Button::with_label("Próxima");
    nav.append(&prev);
    nav.append(&next);
    body.append(&nav);
    let title =
        if target.packs() { "Explorar modpacks" } else { "Explorar mods" };
    let view =
        Rc::new(Browser {
                ui: ui.clone(),
                target,
                source: source.clone(),
                query: query.clone(),
                results,
                previous: prev.clone(),
                next: next.clone(),
                offset: Cell::new(0),
                epoch: Cell::new(0),
            });
    let weak = Rc::downgrade(&view);
    source.connect_selected_notify(move |_|
            if let Some(v) = weak.upgrade() { v.load(0) });
    let weak = Rc::downgrade(&view);
    query.connect_search_changed(move |_|
            if let Some(v) = weak.upgrade() { v.load(0) });
    let weak = Rc::downgrade(&view);
    prev.connect_clicked(move |_|
            if let Some(v) = weak.upgrade() {
                v.load(v.offset.get().saturating_sub(PAGE))
            });
    let weak = Rc::downgrade(&view);
    next.connect_clicked(move |_|
            if let Some(v) = weak.upgrade() {
                v.load(v.offset.get() + PAGE)
            });
    let p = page(title, &scroll(&body), None);
    let loaded=Cell::new(false);
    p.connect_shown(move |_| if !loaded.replace(true){view.load(0)});
    ui.nav.push(&p);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn curseforge_import_is_atomic_and_standalone() -> Result<()> {
        use std::io::Write;
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("instances");
        fs::create_dir(&root)?;
        for (loader, valid) in
            [("fabric-0.16.10", true), ("forge-55.0", false)] {
            let pack = tmp.path().join("test.zip");
            let mut archive = zip::ZipWriter::new(fs::File::create(&pack)?);
            let opt = zip::write::SimpleFileOptions::default();
            archive.start_file("manifest.json", opt)?;
            serde_json::to_writer(&mut archive,
                    &json!({
                                "manifestType":"minecraftModpack","manifestVersion":1,"name":loader,
                                "minecraft":{"version":"1.21.1","modLoaders":[{"id":loader}]},
                                "files":[],"overrides":"overrides"
                            }))?;
            archive.start_file("overrides/config/test.txt", opt)?;
            archive.write_all(b"standalone")?;
            archive.finish()?;
            assert_eq!(install_cf(&pack,&root,|_|{}).is_ok(),valid);
            assert_eq!(root.join(loader.replace('.',"_")).exists(),valid);
            if valid {
                assert_eq!(fs::read(root.join(loader.replace('.',"_")).join(".minecraft/config/test.txt"))?,b"standalone");
            }
        }
        Ok(())
    }
    #[test]
    fn search_filters() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("instances");
        fs::create_dir(&root).unwrap();
        let t =
            Target::Mods(library::create(&root, "Test", "1.21.1",
                        Some("0.16.10")).unwrap());
        let cf = search_path(Source::CurseForge, &t, "a & b", 20);
        assert!(cf.contains("classId=6&") && cf.contains("gameVersion=1.21.1")
        && cf.contains("modLoaderType=4") && cf.contains("a%20%26%20b"));
        let mr = search_path(Source::Modrinth, &Target::Packs, "", 0);
        assert!(mr.contains("project_type%3Amodpack"));
    }
}
