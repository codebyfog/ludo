use crate::{
    auth::Profile, library::{Instance, safe_id},
    net::{self, field, relative},
};
use anyhow::{Result, Context, ensure, bail};
use serde_json::Value;
use std::{
    collections::HashMap, fs, path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicUsize, Ordering},
    thread,
};
const CATALOG: &str =
    "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";
type Vars = HashMap<&'static str, String>;

fn document(path: &Path) -> Result<Value> {
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}
fn update_catalog(cache: &Path) -> Result<Value> {
    let v = net::json(CATALOG)?;
    ensure!(v["versions"].is_array(), "Catálogo inválido");
    fs::create_dir_all(cache)?;
    let tmp = tempfile::NamedTempFile::new_in(cache)?;
    serde_json::to_writer(tmp.as_file(), &v)?;
    tmp.persist(cache.join("catalog.json"))?;
    Ok(v)
}
pub fn versions(cache: &Path) -> Result<Vec<String>> {
    let v = match update_catalog(cache) {
        Ok(v) => v,
        Err(e) => document(&cache.join("catalog.json")).map_err(|_| e)?,
    };
    let ids: Vec<_> = v["versions"].as_array().context("Catálogo inválido")?.iter()
        .filter(|v| v["type"] == "release")
        .filter_map(|v| v["id"].as_str().map(str::to_owned)).collect();
    ensure!(!ids.is_empty(), "Nenhuma versão disponível");
    Ok(ids)
}
fn manifest(cache: &Path, id: &str) -> Result<Value> {
    ensure!(safe_id(id),"Versão inválida");
    let dst = cache.join("versions").join(id).join("version.json");
    let index = cache.join("catalog.json");
    let lookup =
        |v: &Value|
            v["versions"].as_array()?.iter().find(|item|
                        item["id"] == id).cloned();
    let item =
        match document(&index).ok().as_ref().and_then(lookup) {
            Some(v) => v,
            None => {
                lookup(&update_catalog(cache)?).context("Versão ausente no catálogo da Mojang")?
            }
        };
    net::fetch(field(&item, "url")?, field(&item, "sha1")?, &dst)?;
    document(&dst)
}
fn allowed(obj: &Value, demo: bool) -> bool {
    let Some(rules) = obj["rules"].as_array() else { return true };
    let mut yes = false;
    for rule in rules {
        let os = &rule["os"];
        if os["name"].as_str().is_some_and(|v| v != "linux") ||
                    os["arch"].as_str().is_some_and(|v|
                            v != "x86_64" && v != "amd64") || !os["version"].is_null() {
            continue
        }
        if rule["features"].as_object().is_some_and(|m|
                    m.iter().any(|(k, v)|
                            v.as_bool() != Some(k == "is_demo_user" && demo))) {
            continue
        }
        yes = rule["action"] == "allow";
    }
    yes
}
fn args(entries: &Value, vars: &Vars, demo: bool) -> Result<Vec<String>> {
    fn expand(raw: &str, vars: &Vars) -> Result<String> {
        let mut rest = raw;
        let mut s = String::new();
        while let Some((prefix, tail)) = rest.split_once("${") {
            let (name, next) =
                tail.split_once('}').context("Argumento inválido")?;
            s.push_str(prefix);
            s.push_str(vars.get(name).with_context(||
                            format!("Parâmetro incompatível: {name}"))?);
            rest = next;
        }
        s.push_str(rest);
        Ok(s)
    }
    let mut result = vec![];
    for a in
        entries.as_array().context("Formato de argumentos incompatível")? {
        if let Some(s) = a.as_str() {
            result.push(expand(s, vars)?);
            continue
        }
        if !allowed(a, demo) { continue }
        if let Some(s) = a["value"].as_str() {
            result.push(expand(s, vars)?)
        } else {
            for s in a["value"].as_array().context("Argumentos inválidos")? {
                result.push(expand(s.as_str().context("Argumento inválido")?,
                            vars)?)
            }
        }
    }
    Ok(result)
}
fn artifact(base: &Path, a: &Value) -> Result<PathBuf> {
    let dst = relative(base, field(a, "path")?)?;
    net::fetch(field(a, "url")?, field(a, "sha1")?, &dst)?;
    Ok(dst)
}
fn assets(cache: &Path, v: &Value, update: &(impl Fn(String) + Sync))
    -> Result<()> {
    let id = field(v, "id")?;
    ensure!(safe_id(id),"Índice de recursos inválido");
    let index = cache.join(format!("indexes/{id}.json"));
    net::fetch(field(v, "url")?, field(v, "sha1")?, &index)?;
    let v = document(&index)?;
    ensure!(v["virtual"]!=true &&
    v["map_to_resources"]!=true,"Formato antigo de recursos ainda incompatível");
    let mut hashes = vec![];
    for a in v["objects"].as_object().context("Índice inválido")?.values() {
        hashes.push(net::hash(field(a, "hash")?)?)
    }
    hashes.sort_unstable();
    hashes.dedup();
    let done = AtomicUsize::new(0);
    let next = AtomicUsize::new(0);
    let stop = std::sync::atomic::AtomicBool::new(false);
    thread::scope(|scope| -> Result<()>
            {
                let mut workers = vec![];
                for _ in 0..6 {
                    workers.push(scope.spawn(|| -> Result<()>
                                {
                                    while !stop.load(Ordering::Relaxed) {
                                        let Some(&h) =
                                            hashes.get(next.fetch_add(1,
                                                    Ordering::Relaxed)) else { break };
                                        let key = format!("{}/{h}",&h[..2]);
                                        if let Err(e) =
                                                net::fetch(&format!("https://resources.download.minecraft.net/{key}"),
                                                    h, &cache.join("objects").join(key)) {
                                            stop.store(true, Ordering::Relaxed);
                                            return Err(e)
                                        }
                                        let n = done.fetch_add(1, Ordering::Relaxed) + 1;
                                        if n % 100 == 0 || n == hashes.len() {
                                            update(format!("Recursos · {n} de {}",hashes.len()))
                                        }
                                    }
                                    Ok(())
                                }));
                }
                for w in workers {
                    w.join().map_err(|_|
                                    anyhow::anyhow!("Falha ao preparar recursos"))??
                }
                Ok(())
            })
}
pub fn launch(i: &Instance, cache: &Path, profile: Option<&Profile>,
    update: &(impl Fn(String) + Sync), prefs: &crate::settings::Settings)
    -> Result<()> {
    launch_with_java(i, cache, profile, update, prefs.java.as_ref(),
        prefs.memory)
}
fn launch_with_java(i: &Instance, cache: &Path, profile: Option<&Profile>,
    update: &(impl Fn(String) + Sync), java: &std::ffi::OsStr, memory: u32)
    -> Result<()> {
    ensure!(cfg!(all(target_os="linux",target_arch="x86_64")) &&
    (i.vanilla ||
    i.fabric.is_some()),"Esta configuração ainda não é compatível com o Ludo.");
    update("Consultando a versão…".into());
    let mut m = manifest(cache, &i.version)?;
    if let Some(loader) = &i.fabric {
        update("Preparando o Fabric Loader…".into());
        crate::fabric::merge(cache, &mut m, &i.version, loader)?;
    }
    ensure!(m["arguments"].is_object(),"Este formato de argumentos ainda não é compatível.");
    let check =
        Command::new(&java).args(["-XshowSettings:properties",
                                "-version"]).output().context("Java não encontrado. Configure LUDO_JAVA.")?;
    let details = String::from_utf8_lossy(&check.stderr);
    let installed =
        details.lines().find_map(|l|
                    l.trim().strip_prefix("java.specification.version = ")).and_then(|s|
                s.trim_start_matches("1.").parse::<u64>().ok());
    let needed =
        m["javaVersion"]["majorVersion"].as_u64().context("Versão de Java ausente")?;
    ensure!(check.status.success() &&
    installed==Some(needed),"Selecione Java {needed} nas preferências.");
    let game =
        if i.path.join("minecraft").is_dir() {
            i.path.join("minecraft")
        } else { i.path.join(".minecraft") };
    fs::create_dir_all(&game)?;
    let native = cache.join("natives").join(&i.version);
    fs::create_dir_all(&native)?;
    let libs = cache.join("libraries");
    let mut cp = vec![];
    let libraries =
        m["libraries"].as_array().context("Bibliotecas ausentes")?;
    for (n, lib) in libraries.iter().enumerate() {
        if !allowed(lib, false) { continue }
        ensure!(lib["natives"].is_null(),"Esta versão usa um formato antigo de bibliotecas nativas.");
        update(format!("Bibliotecas · {} de {}",n+1,libraries.len()));
        cp.push(artifact(&libs, &lib["downloads"]["artifact"])?);
    }
    let client = &m["downloads"]["client"];
    let jar = cache.join("versions").join(&i.version).join("client.jar");
    net::fetch(field(client, "url")?, field(client, "sha1")?, &jar)?;
    cp.push(jar);
    let assets_dir = cache.join("assets");
    assets(&assets_dir, &m["assetIndex"], update)?;
    let mut vars =
        Vars::from([("classpath",
                        std::env::join_paths(cp)?.into_string().map_err(|_|
                                    anyhow::anyhow!("Caminho Java inválido"))?),
                    ("classpath_separator", ":".into()),
                    ("library_directory", libs.display().to_string()),
                    ("launcher_name", "Ludo".into()),
                    ("launcher_version", "0.3.0".into()),
                    ("version_name", i.version.clone()),
                    ("version_type", field(&m, "type")?.into()),
                    ("natives_directory", native.display().to_string()),
                    ("game_directory", game.display().to_string()),
                    ("assets_root", assets_dir.display().to_string()),
                    ("assets_index_name",
                        field(&m["assetIndex"], "id")?.into()),
                    ("user_type", "msa".into()),
                    ("user_properties", "{}".into())]);
    vars.extend([("auth_player_name",
                    profile.map_or("Player", |p| &p.name).into()),
                ("auth_uuid",
                    profile.map_or("00000000000000000000000000000000",
                            |p| &p.uuid).into()),
                ("auth_access_token",
                    profile.map_or("0", |p| &p.token).into()),
                ("clientid", profile.map_or("", |p| &p.client).into()),
                ("auth_xuid", profile.map_or("", |p| &p.xuid).into())]);
    let demo = profile.is_none();
    let mut game_args = args(&m["arguments"]["game"], &vars, demo)?;
    if demo && !game_args.iter().any(|s| s == "--demo") {
        game_args.push("--demo".into())
    }
    let log = fs::File::create(i.path.join("ludo-game.log"))?;
    let mut cmd = Command::new(java);
    cmd.current_dir(&game).arg(format!("-Xmx{memory}M")).args(args(&m["arguments"]["jvm"],
                &vars, demo)?);
    if let Some(logging) = m["logging"]["client"].as_object() {
        let f = &logging["file"];
        let dst = relative(&assets_dir.join("log_configs"), field(f, "id")?)?;
        net::fetch(field(f, "url")?, field(f, "sha1")?, &dst)?;
        cmd.arg(logging["argument"].as_str().context("Configuração de log inválida")?.replace("${path}",
                &dst.to_string_lossy()));
    }
    let mut child =
        cmd.arg(field(&m,
                                        "mainClass")?).args(game_args).stdout(Stdio::from(log.try_clone()?)).stderr(Stdio::from(log)).spawn()?;
    update("Minecraft em execução".into());
    if !child.wait()?.success() {
        bail!("O jogo encerrou com erro. Consulte ludo-game.log na pasta da instância.")
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn demo_rules_and_arguments() {
        let list =
            json!(["--name","${name}",{"rules":[{"action":"allow","features":{"is_demo_user":true}}],"value":"--demo"},{"rules":[{"action":"allow","os":{"name":"windows"}}],"value":"windows"}]);
        let vars = Vars::from([("name", "um nome".into())]);
        assert_eq!(args(&list,&vars,true).unwrap(),["--name","um nome","--demo"]);
        assert_eq!(args(&list,&vars,false).unwrap(),["--name","um nome"]);
        assert!(args(&json!(["${missing}"]),&vars,false).is_err());
    }
    #[test]
    fn offline_demo_reaches_java() -> Result<()> {
        use std::os::unix::fs::PermissionsExt;
        use gtk::glib::{Checksum, ChecksumType};
        use serde_json::json;
        fn cached(path: &Path, bytes: &[u8]) -> Result<String> {
            fs::create_dir_all(path.parent().unwrap())?;
            fs::write(path, bytes)?;
            let mut sum = Checksum::new(ChecksumType::Sha1).unwrap();
            sum.update(bytes);
            Ok(sum.string().unwrap().into())
        }
        let temp = tempfile::tempdir()?;
        let cache = temp.path().join("cache");
        let root = temp.path().join("instances");
        fs::create_dir(&root)?;
        let instance =
            crate::library::create(&root, "Teste com espaço", "1.21.1",
                    None)?;
        let version = cache.join("versions/1.21.1");
        let client = cached(&version.join("client.jar"), b"client fixture")?;
        let index =
            cached(&cache.join("assets/indexes/test.json"),
                    br#"{"objects":{}}"#)?;
        let doc =
            json!({
                    "type":"release","mainClass":"test.Main","javaVersion":{"majorVersion":21},
                    "arguments":{"game":["--gameDir","${game_directory}"],"jvm":["-cp","${classpath}"]},
                    "libraries":[],"downloads":{"client":{"url":"https://example.invalid/client","sha1":client}},
                    "assetIndex":{"id":"test","url":"https://example.invalid/assets","sha1":index}
                });
        let hash =
            cached(&version.join("version.json"),
                    &serde_json::to_vec(&doc)?)?;
        fs::write(cache.join("catalog.json"),
                serde_json::to_vec(&json!({"versions":[{"id":"1.21.1","url":"https://example.invalid/version","sha1":hash}]}))?)?;
        let fake = temp.path().join("java");
        fs::write(&fake,
                r#"#!/bin/sh
if [ "$1" = "-XshowSettings:properties" ]; then
  echo 'java.specification.version = 21' >&2
else
  printf '%s\n' "$@" > received.txt
fi
"#)?;
        fs::set_permissions(&fake, fs::Permissions::from_mode(0o755))?;
        launch_with_java(&instance, &cache, None, &|_| {}, fake.as_os_str(),
                2048)?;
        let game = instance.path.join(".minecraft");
        let output = fs::read_to_string(game.join("received.txt"))?;
        assert!(output.lines().any(|s|s==game.to_str().unwrap()));
        assert!(output.lines().any(|s|s=="--demo"));
        assert!(output.lines().any(|s|s=="test.Main"));
        Ok(())
    }

}
