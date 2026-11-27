use crate::{library, net};
use anyhow::{Result, Context, ensure};
use serde_json::Value;
use std::{
    fs, io::{Read, Write},
    path::{Path, PathBuf},
    collections::HashSet,
};
use zip::ZipArchive;

fn target(root: &Path, raw: &str) -> Result<PathBuf> {
    ensure!(!raw.contains('\\') && !raw.contains('\0') &&
    !raw.contains(':'),"Caminho inválido no modpack");
    net::relative(root, raw)
}
pub fn install(file: &Path, root: &Path, update: impl Fn(String))
    -> Result<String> {
    let mut zip = ZipArchive::new(fs::File::open(file)?)?;
    let index: Value =
        {
            let mut f =
                zip.by_name("modrinth.index.json").context("Índice Modrinth ausente")?;
            ensure!(f.size()<=16*1024*1024,"Índice do modpack muito grande");
            let mut bytes = vec![];
            f.read_to_end(&mut bytes)?;
            serde_json::from_slice(&bytes)?
        };
    ensure!(index["formatVersion"]==1 &&
    index["game"]=="minecraft","Formato de modpack incompatível");
    let deps =
        index["dependencies"].as_object().context("Dependências ausentes")?;
    ensure!(deps.keys().all(|k|matches!(k.as_str(),"minecraft"|"fabric-loader")),"O Ludo executa pacotes vanilla e Fabric. O carregador deste pacote ainda não é compatível.");
    let mc = net::field(&index["dependencies"], "minecraft")?;
    let name = net::field(&index, "name")?;
    let loader =
        deps.get("fabric-loader").map(|v|
                        v.as_str().context("Versão Fabric inválida")).transpose()?;
    let stage =
        tempfile::Builder::new().prefix(".ludo-pack-").tempdir_in(root.parent().context("Diretório inválido")?)?;
    let staged = stage.path().join("instances");
    fs::create_dir(&staged)?;
    let item = library::create(&staged, name, mc, loader)?;
    let game = item.path.join(".minecraft");
    let mut seen = HashSet::new();
    let files =
        index["files"].as_array().context("Lista de arquivos ausente")?;
    for (n, f) in files.iter().enumerate() {
        if matches!(f["env"]["client"].as_str(),Some("unsupported"|"optional"))
            {
            continue
        }
        let path = target(&game, net::field(f, "path")?)?;
        ensure!(seen.insert(path.clone()),"Arquivo duplicado no índice");
        let sha = net::field(&f["hashes"], "sha1")?;
        let urls = f["downloads"].as_array().context("URLs ausentes")?;
        update(format!("Modpack · {} de {}",n+1,files.len()));
        let mut result =
            Err(anyhow::anyhow!("Download do modpack indisponível"));
        for url in urls.iter().filter_map(Value::as_str) {
            // Only use Modrinth's distribution hosts for automatic mod downloads.
            if !url.starts_with("https://cdn.modrinth.com/") &&
                    !url.starts_with("https://cdn-raw.modrinth.com/") {
                continue
            }
            result = net::fetch(url, sha, &path);
            if result.is_ok() { break }
        }
        result?;
    }
    let mut bytes = 0u64;
    for prefix in ["overrides/", "client-overrides/"] {
        for n in 0..zip.len() {
            let mut f = zip.by_index(n)?;
            let Some(raw) = f.name().strip_prefix(prefix) else { continue };
            if raw.is_empty() || f.is_dir() { continue }
            let dest = target(&game, raw)?;
            ensure!(!f.is_symlink(),"Links simbólicos não são aceitos no modpack");
            bytes = bytes.checked_add(f.size()).context("Tamanho inválido")?;
            ensure!(bytes<=4*1024*1024*1024,"Os arquivos extras excedem 4 GiB");
            fs::create_dir_all(dest.parent().unwrap())?;
            let mut output = fs::File::create(&dest)?;
            let size = f.size();
            ensure!(std::io::copy(&mut (&mut f).take(size+1),&mut
            output)?==size,"Tamanho incorreto no ZIP");
            output.flush()?;
        }
    }
    let dst = root.join(item.path.file_name().context("Instância sem ID")?);
    fs::create_dir(&dst).context("Já existe uma instância com esse nome ou a biblioteca está indisponível")?;
    if let Err(e) = fs::rename(&item.path, &dst) {
        let _ = fs::remove_dir(&dst);
        return Err(e.into())
    }
    Ok(name.to_string())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn import_fixture() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let archive = dir.path().join("demo.mrpack");
        let mut w = zip::ZipWriter::new(fs::File::create(&archive)?);
        let opts = zip::write::SimpleFileOptions::default();
        w.start_file("modrinth.index.json", opts)?;
        w.write_all(br#"{"formatVersion":1,"game":"minecraft","name":"Pacote","files":[],"dependencies":{"minecraft":"1.21.1","fabric-loader":"0.16.10"}}"#)?;
        w.start_file("overrides/options.txt", opts)?;
        w.write_all(b"base")?;
        w.start_file("client-overrides/options.txt", opts)?;
        w.write_all(b"client")?;
        w.finish()?;
        let root = dir.path().join("instances");
        fs::create_dir(&root)?;
        assert_eq!(install(&archive,&root,|_|{})?,"Pacote");
        assert_eq!(fs::read(root.join("Pacote/.minecraft/options.txt"))?,b"client");
        assert!(install(&archive,&root,|_|{}).is_err());
        assert!(target(&root,"../config").is_err());
        Ok(())
    }
}
