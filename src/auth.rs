use crate::net::{api, field};
use anyhow::{Result, bail, ensure};
use serde_json::{json, Value};
use std::{thread, time::{Duration, Instant}};

pub struct Profile {
    pub name: String,
    pub uuid: String,
    pub token: String,
    pub xuid: String,
    pub client: String,
}
fn post(url: &str, v: Value) -> Result<Value> {
    api(url, Some(("application/json", v.to_string())), None)
}
fn encode(s: &str) -> String {
    gtk::glib::uri_escape_string(s, None::<&str>, false).to_string()
}

pub fn login(id: &str, update: &impl Fn(String)) -> Result<Profile> {
    ensure!(!id.trim().is_empty(),"Informe o ID do aplicativo Microsoft nas preferências.");
    let base = "https://login.microsoftonline.com/consumers/oauth2/v2.0";
    let form =
        |path: &str, s: String|
            api(&format!("{base}/{path}"),
                Some(("application/x-www-form-urlencoded", s)), None);
    let device =
        form("devicecode",
                format!("client_id={}&scope=XboxLive.SignIn",encode(&id)))?;
    let code = device["device_code"].as_str().filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("Microsoft: resposta de autorização incompleta. Tente entrar novamente."))?;
    update(format!("Abra {} e insira o código {}",field(&device,"verification_uri")?,field(&device,"user_code")?));
    let end =
        Instant::now() +
            Duration::from_secs(device["expires_in"].as_u64().unwrap_or(900).min(1800));
    let mut interval = device["interval"].as_u64().unwrap_or(5).clamp(1, 60);
    let msa =
        loop {
            ensure!(Instant::now()<end,"O código expirou. Inicie a sessão novamente.");
            thread::sleep(Duration::from_secs(interval));
            let v =
                form("token",
                        format!("grant_type=urn:ietf:params:oauth:grant-type:device_code&client_id={}&device_code={}",encode(&id),encode(code)))?;
            if let Some(t) = v["access_token"].as_str() { break t.to_owned() }
            match v["error"].as_str() {
                Some("authorization_pending") => (),
                Some("slow_down") => interval += 5,
                other =>
                    bail!("Login Microsoft interrompido ({})",other.unwrap_or("resposta inválida")),
            }
        };
    update("Verificando a conta Xbox…".into());
    let xbox =
        post("https://user.auth.xboxlive.com/user/authenticate",
                json!({"Properties":{"AuthMethod":"RPS","SiteName":"user.auth.xboxlive.com","RpsTicket":format!("d={msa}")},"RelyingParty":"http://auth.xboxlive.com","TokenType":"JWT"}))?;
    let xsts =
        post("https://xsts.auth.xboxlive.com/xsts/authorize",
                json!({"Properties":{"SandboxId":"RETAIL","UserTokens":[field(&xbox,"Token")?]},"RelyingParty":"rp://api.minecraftservices.com/","TokenType":"JWT"}))?;
    let claim = &xsts["DisplayClaims"]["xui"][0];
    let identity =
        format!("XBL3.0 x={};{}",field(claim,"uhs")?,field(&xsts,"Token")?);
    let session =
        post("https://api.minecraftservices.com/authentication/login_with_xbox",
                json!({"identityToken":identity}))?;
    let token = field(&session, "access_token")?.to_owned();
    let user =
        api("https://api.minecraftservices.com/minecraft/profile", None,
                Some(&token))?;
    ensure!(user["id"].is_string(),"Não foi possível obter o perfil Minecraft Java desta conta.");
    Ok(Profile {
            name: field(&user, "name")?.into(),
            uuid: field(&user, "id")?.into(),
            token,
            client: id.into(),
            xuid: claim["xid"].as_str().unwrap_or("").into(),
        })
}
