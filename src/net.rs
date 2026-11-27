use anyhow::{Context, Result, ensure, bail};
use serde_json::Value;
use std::{
    io::{Read, Write},
    path::{Component, Path, PathBuf},
    fs, process::{Command, Stdio},
};
use gtk::glib::{Checksum, ChecksumType};

pub fn curl() -> Command {
    let mut c = Command::new("curl");
    c.args(["-q", "--silent", "--show-error", "--proto", "=https",
                "--user-agent", "Ludo-Launcher/0.3", "--connect-timeout", "15", "--max-time", "180"]);
    c
}
pub fn json(url: &str) -> Result<Value> {
    let out = curl().args(["--fail", url]).output().context("Instale curl")?;
    ensure!(out.status.success(),"Falha ao baixar o catálogo ({})",out.status);
    Ok(serde_json::from_slice(&out.stdout)?)
}
pub fn api(url: &str, body: Option<(&str, String)>, bearer: Option<&str>)
    -> Result<Value> {
    let mut cmd = curl();
    // curl receives all credentials through its stdin configuration.
    fn quoted(x: &str) -> Result<String> {
        ensure!(!x.chars().any(char::is_control),"Caractere inválido na resposta de autenticação");
        Ok(format!("\"{}\"",x.replace('\\',"\\\\").replace('"',"\\\"")))
    }
    let mut config = String::new();
    if let Some((kind, data)) = body {
        config +=
            &format!("header = {}\ndata-binary = {}\n",quoted(&format!("Content-Type: {kind}"))?,quoted(&data)?);
    }
    if let Some(token) = bearer {
        config +=
            &format!("header = {}\n",quoted(&format!("Authorization: Bearer {token}"))?);
    }
    let mut p =
        cmd.args(["--write-out", "\n%{http_code}", "--config", "-",
                                    url]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
    p.stdin.take().unwrap().write_all(config.as_bytes())?;
    let out = p.wait_with_output()?;
    ensure!(out.status.success(),"Falha de conexão no login");
    let stage = match url {
        u if u.ends_with("/devicecode") => "Microsoft · solicitar código",
        u if u.ends_with("/token") => "Microsoft · confirmar login",
        u if u.contains("xsts.auth.") => "Xbox · autorização",
        u if u.contains("user.auth.") => "Xbox · autenticação",
        u if u.ends_with("/profile") => "Minecraft · perfil",
        _ => "Minecraft · autenticação",
    };
    parse_auth_response(stage, &out.stdout, url.ends_with("/token"))
}

fn parse_auth_response(stage: &str, output: &[u8], polling: bool) -> Result<Value> {
    let boundary = output.iter().rposition(|b| *b == b'\n').context("Status HTTP ausente no login")?;
    let status: u16 = std::str::from_utf8(&output[boundary + 1..])?.trim().parse()?;
    let data: Value = serde_json::from_slice(&output[..boundary]).unwrap_or(Value::Null);
    let error = data["error"].as_str();
    if polling && status == 400 && matches!(error, Some("authorization_pending" | "slow_down")) {
        return Ok(data);
    }
    if !(200..300).contains(&status) || error.is_some() {
        let code = error.unwrap_or("solicitação recusada");
        let description = data["error_description"].as_str()
            .or_else(|| data["errorMessage"].as_str()).unwrap_or("");
        let reason: String = description.split("Trace ID:").next().unwrap_or("")
            .trim().chars().take(700).collect();
        let extra = data["XErr"].as_u64().map(|n| format!(" · XErr {n}")).unwrap_or_default();
        bail!("{stage} (HTTP {status} · {code}{extra}){separator}{reason}",
              separator = if reason.is_empty() { "" } else { " — " });
    }
    ensure!(data.is_object(), "{stage}: resposta inválida (HTTP {status})");
    Ok(data)
}

#[cfg(test)]
mod auth_responses {
    use super::*;
    #[test]
    fn device_denial_preserves_provider_reason() {
        let error = parse_auth_response("Microsoft", br#"{"error":"invalid_client","error_description":"AADSTS700016: Application not found. Trace ID: example"}
400"#, false).unwrap_err().to_string();
        assert!(error.contains("HTTP 400") && error.contains("AADSTS700016") && error.contains("invalid_client"));
        assert!(!error.contains("Trace ID"));
    }
    #[test]
    fn handles_success_pending_and_non_json_failures() {
        assert_eq!(parse_auth_response("Microsoft", b"{\"device_code\":\"fixture\"}\n200", false).unwrap()["device_code"], "fixture");
        let pending = b"{\"error\":\"authorization_pending\"}\n400";
        assert!(parse_auth_response("Microsoft", pending, true).is_ok());
        assert!(parse_auth_response("Microsoft", pending, false).is_err());
        assert!(parse_auth_response("Microsoft", b"<html>\n503", false).unwrap_err().to_string().contains("503"));
    }

}
pub fn relative(base: &Path, path: &str) -> Result<PathBuf> {
    ensure!(!path.is_empty() &&
    Path::new(path).components().all(|c|
    matches!(c,Component::Normal(_))),"Caminho inválido no manifesto");
    Ok(base.join(path))
}
pub fn hash(s: &str) -> Result<&str> {
    ensure!(s.len()==40 &&
    s.bytes().all(|b| b.is_ascii_hexdigit()),"SHA-1 inválido");
    Ok(s)
}
fn digest(path: &Path) -> Result<String> {
    let mut f = fs::File::open(path)?;
    let mut sum =
        Checksum::new(ChecksumType::Sha1).context("SHA-1 indisponível")?;
    let mut buf = [0u8; 65536];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 { break }
        sum.update(&buf[..n]);
    }
    Ok(sum.string().context("SHA-1 indisponível")?.to_string())
}
pub fn fetch(url: &str, sha: &str, path: &Path) -> Result<()> {
    hash(sha)?;
    ensure!(url.starts_with("https://"),"Endereço inválido no manifesto");
    if path.is_file() && digest(path)? == sha { return Ok(()) }
    let dir = path.parent().context("Destino inválido")?;
    fs::create_dir_all(dir)?;
    let tmp = tempfile::NamedTempFile::new_in(dir)?;
    let status =
        curl().args(["--fail", "--location", "--proto-redir", "=https", "--retry", "2",
                                    "-o"]).arg(tmp.path()).arg(url).status()?;
    ensure!(status.success(),"Falha ao baixar {url}");
    if digest(tmp.path())? != sha { bail!("Falha de integridade em {url}") }
    tmp.persist(path)?;
    Ok(())
}
pub fn field<'a>(v: &'a Value, k: &str) -> Result<&'a str> {
    v[k].as_str().with_context(|| format!("Campo ausente: {k}"))
}
