use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{fs, path::{Component, Path, PathBuf}};

#[derive(Clone)]
pub struct Instance {
    pub path: PathBuf,
    pub name: String,
    pub version: String,
    pub components: Vec<String>,
    pub vanilla: bool,
    pub loader: Option<String>,
    pub fabric: Option<String>,
}

pub fn safe_id(s: &str) -> bool {
    !s.is_empty() && s.len() < 100 &&
                s.bytes().all(|b|
                        b.is_ascii_alphanumeric() || b"._-".contains(&b)) &&
            matches!(Path::new(s).components().next(),
                Some(Component::Normal(_))) && !s.starts_with('.')
}

pub fn load(path: PathBuf) -> Result<Instance> {
    let cfg = fs::read_to_string(path.join("instance.cfg"))?;
    let key = gtk::glib::KeyFile::new();
    key.load_from_data(&cfg, gtk::glib::KeyFileFlags::NONE)?;
    let name =
        key.string("General",
                    "name").map(|s|
                    s.to_string()).unwrap_or_else(|_|
                path.file_name().unwrap_or_default().to_string_lossy().into());
    let pack: Value =
        serde_json::from_slice(&fs::read(path.join("mmc-pack.json"))?)?;
    let parts =
        pack["components"].as_array().context("Lista de componentes ausente")?;
    let mc =
        parts.iter().find(|c|
                        c["uid"] == "net.minecraft").context("Minecraft ausente")?;
    let version =
        mc["version"].as_str().context("Versão ausente")?.to_owned();
    let vanilla = parts.len() == 1 && !path.join("patches").exists();
    let fabric =
        if parts.len() == 2 && !path.join("patches").exists() {
            parts.iter().find(|p|
                            p["uid"] ==
                                "net.fabricmc.fabric-loader").and_then(|p|
                        p["version"].as_str()).map(str::to_owned)
        } else { None };
    let components =
        parts.iter().map(|v|
                    format!("{} {}",
                        v["cachedName"].as_str().unwrap_or_else(|| match
                        v["uid"].as_str(){Some("net.minecraft")=>"Minecraft",Some("net.fabricmc.fabric-loader")=>"Fabric Loader",Some("net.minecraftforge")=>"Forge",Some("net.neoforged")=>"NeoForge",Some(uid)=>uid,None=>"Componente"}),v["version"].as_str().unwrap_or(""))).collect();
    let loader=parts.iter().find_map(|p|match p["uid"].as_str()? { "net.fabricmc.fabric-loader"=>Some("fabric"),"net.minecraftforge"=>Some("forge"),"net.neoforged"=>Some("neoforge"),"org.quiltmc.quilt-loader"=>Some("quilt"),_=>None }).map(str::to_owned);
    Ok(Instance { loader, path, name, version, components, vanilla, fabric })
}

pub fn scan(root: &Path) -> Result<(Vec<Instance>, Vec<String>)> {
    let mut rows = vec![];
    let mut errors = vec![];
    for item in fs::read_dir(root)? {
        let p = item?.path();
        if p.join("instance.cfg").is_file() {
            match load(p.clone()) {
                Ok(i) => rows.push(i),
                Err(e) => errors.push(format!("{} — {e}", p.display())),
            }
        }
    }
    rows.sort_by_key(|i| i.name.to_lowercase());
    Ok((rows, errors))
}

pub fn create(root: &Path, name: &str, version: &str, loader: Option<&str>)
    -> Result<Instance> {
    let name = name.trim();
    ensure!(!name.is_empty() && name.len() <= 120 &&
    !name.chars().any(char::is_control),
    "Informe um nome de até 120 bytes.");
    ensure!(safe_id(version), "Informe uma versão válida, como 1.21.1.");
    let id =
        name.chars().map(|c|
                    if c.is_alphanumeric() || c == '-' {
                        c
                    } else { '_' }).collect::<String>();
    let path = root.join(id);
    if path.try_exists()? {
        bail!("Já existe uma instância com esse identificador.");
    }
    // Stage outside the instances directory so scans never see partial metadata.
    let tmp =
        tempfile::Builder::new().prefix(".ludo-").tempdir_in(root.parent().context("Pasta sem diretório pai")?)?;
    let key = gtk::glib::KeyFile::new();
    key.set_string("General", "InstanceType", "OneSix");
    key.set_string("General", "name", name);
    fs::write(tmp.path().join("instance.cfg"), key.to_data().as_bytes())?;
    let mut parts =
        vec![json!({"uid":"net.minecraft","version":version,"important":true})];
    if let Some(loader) = loader {
        ensure!(safe_id(loader),"Informe a versão do Fabric Loader.");
        parts.push(json!({"uid":"net.fabricmc.fabric-loader","version":loader}));
    }
    fs::write(tmp.path().join("mmc-pack.json"),
            serde_json::to_vec_pretty(&json!({"formatVersion":1,"components":parts}))?)?;
    fs::create_dir(tmp.path().join(".minecraft"))?;
    // Reserve the destination, then replace our own empty directory atomically.
    fs::create_dir(&path)?;
    if let Err(err) = fs::rename(tmp.path(), &path) {
        let _ = fs::remove_dir(&path);
        return Err(err.into());
    }
    load(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn library_round_trip() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("instances");
        fs::create_dir(&root)?;
        let i = create(&root, "Café & Mods", "1.21.1", None)?;
        assert_eq!(i.name, "Café & Mods");
        assert!(create(&root, &i.name, &i.version,None).is_err());
        assert!(create(&root, "Teste", "../escape",None).is_err());
        fs::create_dir(root.join("broken"))?;
        fs::write(root.join("broken/instance.cfg"), "[General]")?;
        let (rows, errors) = scan(&root)?;
        assert_eq!((rows.len(),errors.len()),(1,1));
        Ok(())
    }
}
