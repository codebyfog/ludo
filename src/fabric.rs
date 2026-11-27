use crate::{library::safe_id, net::{self, field}};
use anyhow::{Result, Context, ensure};
use serde_json::{Value, json};
use std::{path::Path, fs, io::Write};

// Convert Fabric's inherited profile into the same artifact representation as vanilla.
fn maven_path(name: &str) -> Result<String> {
    let parts: Vec<_> = name.split(':').collect();
    ensure!(matches!(parts.len(),3|4) && parts.iter().all(|p|safe_id(p)),
    "Coordenada Maven inválida");
    let group = parts[0].split('.').collect::<Vec<_>>();
    ensure!(group.iter().all(|s|safe_id(s)), "Grupo Maven inválido");
    let suffix = parts.get(3).map(|v| format!("-{v}")).unwrap_or_default();
    Ok(format!("{}/{}/{}/{}-{}{}.jar",group.join("/"),parts[1],parts[2],parts[1],parts[2],suffix))
}
fn normalized(mc: &str, loader: &str) -> Result<Value> {
    let mut p =
        net::json(&format!("https://meta.fabricmc.net/v2/versions/loader/{mc}/{loader}/profile/json"))?;
    ensure!(p["inheritsFrom"]==mc,"Perfil Fabric incompatível");
    for lib in
        p["libraries"].as_array_mut().context("Bibliotecas do Fabric ausentes")?
        {
        let path = maven_path(field(lib, "name")?)?;
        let base = field(lib, "url")?.trim_end_matches('/');
        ensure!(matches!(base,"https://maven.fabricmc.net"|"https://libraries.minecraft.net"|"https://repo.maven.apache.org/maven2"),"Repositório Maven desconhecido");
        let url = format!("{base}/{path}");
        let sha =
            if let Some(sha) = lib["sha1"].as_str() {
                net::hash(sha)?.to_string()
            } else {
                let out =
                    net::curl().arg("--fail").arg(format!("{url}.sha1")).output()?;
                ensure!(out.status.success(),"Não foi possível verificar {path}");
                let raw =
                    std::str::from_utf8(&out.stdout)?.split_whitespace().next().context("SHA-1 ausente")?;
                net::hash(raw)?.to_owned()
            };
        lib["downloads"] =
            json!({"artifact":{"path":path,"url":url,"sha1":sha}});
    }
    Ok(p)
}
pub fn merge(cache: &Path, base: &mut Value, mc: &str, loader: &str)
    -> Result<()> {
    ensure!(safe_id(mc)&&safe_id(loader),"Versão Fabric inválida");
    let dir = cache.join("fabric").join(mc);
    fs::create_dir_all(&dir)?;
    let file = dir.join(format!("{loader}.json"));
    let profile =
        if file.is_file() {
            serde_json::from_slice(&fs::read(file)?)?
        } else {
            let p = normalized(mc, loader)?;
            let mut tmp = tempfile::NamedTempFile::new_in(&dir)?;
            tmp.write_all(&serde_json::to_vec(&p)?)?;
            tmp.persist(file)?;
            p
        };
    base["mainClass"] = profile["mainClass"].clone();
    let mut libs =
        profile["libraries"].as_array().context("Bibliotecas Fabric inválidas")?.clone();
    let module =
        |v: &Value|
            v["name"].as_str().unwrap_or("").split(':').take(2).collect::<Vec<_>>().join(":");
    let overrides: std::collections::HashSet<_> =
        libs.iter().map(module).collect();
    libs.extend(base["libraries"].as_array().context("Bibliotecas ausentes")?.iter().filter(|v|
                    !overrides.contains(&module(v))).cloned());
    base["libraries"] = Value::Array(libs);
    for kind in ["jvm", "game"] {
        if let Some(extra) = profile["arguments"][kind].as_array() {
            base["arguments"][kind].as_array_mut().context("Argumentos ausentes")?.extend(extra.iter().cloned());
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn coordinates() {
        assert_eq!(maven_path("net.fabricmc:fabric-loader:0.16.10").unwrap(),"net/fabricmc/fabric-loader/0.16.10/fabric-loader-0.16.10.jar");
        assert!(maven_path("n..x:mod:1").is_err());
        assert!(maven_path("ok:mod:../x").is_err());
    }
}
