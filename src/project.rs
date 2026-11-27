use super::{Project, Source, Target, MR, cf_data, select};
use crate::{Ui, margins, net, page, scroll};
use adw::prelude::*;
use gtk::{gdk, gio, glib};
use serde_json::Value;
use anyhow::{Result, Context, ensure};
use std::{fs, io::Write, process::{Command,Stdio}, rc::Rc, path::PathBuf, sync::{Mutex,Condvar}};
use std::cell::Cell;

#[derive(Clone)]
struct Photo { url:String, caption:String }
enum Block { Text(String,String), Photo(Photo) }
struct Content { blocks:Vec<Block>, photos:Vec<Photo>, downloads:Option<u64>, tags:Vec<String> }

fn photo(url:&str,caption:&str)->Option<Photo>{
    url.starts_with("https://").then(||Photo{url:url.into(),caption:caption.into()})
}

fn cache_image(url:&str)->Result<PathBuf>{
    ensure!(url.starts_with("https://") && !url.chars().any(char::is_control),"Endereço de imagem inválido");
    let dir=glib::user_cache_dir().join("ludo/catalog-images");
    fs::create_dir_all(&dir)?;
    let key=glib::compute_checksum_for_string(glib::ChecksumType::Sha256,url);
    let path=dir.join(key.context("SHA-256 indisponível")?.as_str());
    if path.is_file(){return Ok(path)}
    let file=tempfile::NamedTempFile::new_in(dir)?;
    let output=net::curl().args(["--fail","--location","--proto-redir","=https","--max-time","18","--max-filesize","12582912","-o"]).arg(file.path()).arg(url).output()?;
    ensure!(output.status.success(),"Imagem indisponível");
    ensure!(file.as_file().metadata()?.len()<=12*1024*1024,"Imagem muito grande");
    file.persist(&path)?;
    Ok(path)
}
fn image_bytes(url:&str,width:i32,height:i32)->Result<glib::Bytes>{
    static COUNT:Mutex<usize>=Mutex::new(0);
    static WAKE:Condvar=Condvar::new();
    let mut count=WAKE.wait_while(COUNT.lock().unwrap(),|n|*n>=4).unwrap();
    *count+=1;drop(count);
    let result=(||{
        let path=cache_image(url)?;
        let pix=gtk::gdk_pixbuf::Pixbuf::from_file_at_scale(&path,width,height,true)
            .inspect_err(|_|{let _=fs::remove_file(&path);})?;
        Ok(glib::Bytes::from_owned(pix.save_to_bufferv("png",&[])?))
    })();
    *COUNT.lock().unwrap()-=1; WAKE.notify_one();result
}
fn picture(url:&str,w:i32,h:i32,icon:bool)->gtk::Stack{
    let stack=gtk::Stack::new();
    if icon{stack.set_size_request(w,h);stack.set_valign(gtk::Align::Center)}else{stack.set_height_request(220);stack.set_hexpand(true)}
    let fallback=gtk::Image::from_icon_name(if icon{"application-x-addon-symbolic"}else{"image-missing-symbolic"});
    fallback.set_pixel_size(if icon{24}else{40});stack.add_named(&fallback,Some("fallback"));
    let url=url.to_owned();let loaded=Cell::new(false);
    stack.connect_map(move|s|{
        if loaded.replace(true)||url.is_empty(){return}
        let weak=s.downgrade();let url=url.clone();
        glib::MainContext::default().spawn_local(async move{
            let result=gio::spawn_blocking(move||image_bytes(&url,w,h)).await;
            let Some(stack)=weak.upgrade() else{return};
            if let Ok(Ok(bytes))=result && let Ok(texture)=gdk::Texture::from_bytes(&bytes){
                let p=gtk::Picture::for_paintable(&texture);
                p.set_can_shrink(true);
                p.set_content_fit(gtk::ContentFit::Contain);
                stack.add_named(&p,Some("photo"));stack.set_visible_child_name("photo");
            }else if !icon{stack.set_tooltip_text(Some("Não foi possível carregar a imagem"))}
        });
    });stack
}
pub(super) fn thumbnail(icon:Option<&str>,size:i32)->gtk::Stack{picture(icon.unwrap_or(""),size,size,true)}

fn pandoc(input:&str,from:&str,to:&str)->Result<Vec<u8>>{
    let mut child=Command::new("pandoc").args(["--sandbox","-f",from,"-t",to,"--wrap=none"])
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
    child.stdin.take().unwrap().write_all(input.as_bytes())?;
    let out=child.wait_with_output()?;
    ensure!(out.status.success(),"Falha ao ler a descrição");Ok(out.stdout)
}
fn words(v:&Value)->String{
    match v["t"].as_str(){
        Some("Str")=>v["c"].as_str().unwrap_or("").into(),
        Some("Space"|"SoftBreak")=>" ".into(),Some("LineBreak")=>"\n".into(),
        Some("Code")=>v["c"][1].as_str().unwrap_or("").into(),
        Some("Image"|"Link"|"Span"|"Quoted")=>v["c"][1].as_array().into_iter().flatten().map(words).collect(),
        _=>v["c"].as_array().into_iter().flatten().map(words).collect()
    }
}
fn inlines(items:&Value,text:&mut String,blocks:&mut Vec<Block>,style:&str){
    for item in items.as_array().into_iter().flatten(){
        let c=&item["c"];
        match item["t"].as_str(){
            Some("Image")=>{
                let caption=words(item);
                if let Some(p)=photo(c[2][0].as_str().unwrap_or(""),&caption){
                    flush(text,blocks,style);
                    blocks.push(Block::Photo(p))
                }else{text.push_str(&caption)}
            }
            Some("Span"|"Link"|"Quoted")=>inlines(&c[1],text,blocks,style),
            Some("Strong"|"Emph"|"Strikeout"|"Underline"|"Superscript"|"Subscript"|"SmallCaps")=>inlines(c,text,blocks,style),
            _=>text.push_str(&words(item))
        }
    }
}
fn flush(text:&mut String,out:&mut Vec<Block>,style:&str){
    if !text.trim().is_empty(){out.push(Block::Text(style.into(),text.trim().into()))}
    text.clear()
}
fn walk(v:&Value,out:&mut Vec<Block>,prefix:&str){
    let c=&v["c"];
    match v["t"].as_str(){
        Some("Header"|"Plain"|"Para")=>{
            let heading=v["t"]=="Header";
            let style=if heading{"title-3"}else{"body"};
            let mut s=prefix.to_string();inlines(if heading{&c[2]}else{c},&mut s,out,style);flush(&mut s,out,style);
        }
        Some("CodeBlock")=>out.push(Block::Text("monospace".into(),c[1].as_str().unwrap_or("").into())),
        Some("BulletList"|"OrderedList")=>{
            let numbered=v["t"]=="OrderedList";
            for (n,item) in (if numbered{&c[1]}else{c}).as_array().into_iter().flatten().enumerate(){
                let mark=if numbered{format!("{}. ",c[0][0].as_u64().unwrap_or(1)+n as u64)}else{"• ".into()};
                for (i,b) in item.as_array().into_iter().flatten().enumerate(){walk(b,out,if i==0{&mark}else{""})}
            }
        }
        Some("Div"|"BlockQuote"|"Figure")=>{
            let nodes=match v["t"].as_str(){Some("Div")=>&c[1],Some("Figure")=>&c[2],_=>c};
            for b in nodes.as_array().into_iter().flatten(){walk(b,out,"")}
        }
        _=>{
            fn children(v:&Value,out:&mut Vec<Block>){
                if v.get("t").is_some(){walk(v,out,"")}
                else if let Some(arr)=v.as_array(){for child in arr{children(child,out)}}
            }
            if let Some(arr)=c.as_array(){for child in arr{children(child,out)}}
        }
    }
}
fn parse(body:&str,source:Source)->Result<Vec<Block>>{
    if body.trim().is_empty(){return Ok(vec![])}
    let html=match source{Source::CurseForge=>body.into(),Source::Modrinth=>String::from_utf8(pandoc(body,"gfm+raw_html","html5")?)?};
    let doc:Value=serde_json::from_slice(&pandoc(&html,"html","json")?)?;
    let mut out=vec![];
    for b in doc["blocks"].as_array().context("Descrição inválida")?{walk(b,&mut out,"")}
    Ok(out)
}
fn fetch(source:Source,id:&str)->Result<Content>{
    let (meta,body)=match source{
        Source::Modrinth=>{let v=net::json(&format!("{MR}/project/{id}"))?;let body=v["body"].as_str().unwrap_or("").to_owned();(v,body)}
        Source::CurseForge=>{let v=cf_data(&format!("/mods/{id}"))?;let body=cf_data(&format!("/mods/{id}/description"))?;(v["data"].clone(),body["data"].as_str().unwrap_or("").into())}
    };
    let (gallery,count)=match source{Source::Modrinth=>("gallery","downloads"),Source::CurseForge=>("screenshots","downloadCount")};
    let photos=meta[gallery].as_array().into_iter().flatten().filter_map(|f|photo(f["url"].as_str()?,f["title"].as_str().unwrap_or(""))).collect();
    let tags=meta["categories"].as_array().into_iter().flatten().filter_map(|c|c.as_str().or(c["name"].as_str())).take(5).map(str::to_owned).collect();
    let blocks=parse(&body,source).unwrap_or_else(|_|vec![Block::Text("caption".into(),"Instale pandoc para formatar a descrição completa.".into()),Block::Text("body".into(),body)]);
    Ok(Content{photos,blocks,tags,downloads:meta[count].as_u64()})
}

fn label(text:&str,style:&str)->gtk::Label{
    let w=gtk::Label::new(Some(text));
    w.set_wrap(true);w.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    w.set_xalign(0.0);w.set_selectable(true);w.add_css_class(style);w
}
fn figure(p:&Photo)->gtk::Box{
    let box_=gtk::Box::new(gtk::Orientation::Vertical,6);
    let img=picture(&p.url,1000,460,false);
    img.add_css_class("card");img.set_overflow(gtk::Overflow::Hidden);
    if !p.caption.is_empty(){img.update_property(&[gtk::accessible::Property::Label(&p.caption)]);}
    box_.append(&img);
    if !p.caption.is_empty(){box_.append(&label(&p.caption,"caption"))}
    box_
}
fn gallery(items:Vec<Photo>)->gtk::Box{
    let section=gtk::Box::new(gtk::Orientation::Vertical,8);
    let bar=gtk::Box::new(gtk::Orientation::Horizontal,6);
    let title=label("Galeria","heading");title.set_hexpand(true);bar.append(&title);
    let count=gtk::Label::new(None);count.add_css_class("dim-label");bar.append(&count);
    let prev=gtk::Button::builder().icon_name("go-previous-symbolic").tooltip_text("Imagem anterior").build();
    let next=gtk::Button::builder().icon_name("go-next-symbolic").tooltip_text("Próxima imagem").build();
    if items.len()>1{bar.append(&prev);bar.append(&next)}
    section.append(&bar);
    let frame=gtk::Box::new(gtk::Orientation::Vertical,0);section.append(&frame);
    let pos=Rc::new(Cell::new(0usize));
    let previous=prev.downgrade();let following=next.downgrade();
    let render=Rc::new(move |i:usize|{
        if let Some(w)=frame.first_child(){frame.remove(&w)}
        frame.append(&figure(&items[i]));
        count.set_text(&format!("{} / {}",i+1,items.len()));
        if let Some(b)=previous.upgrade(){b.set_sensitive(i>0)}
        if let Some(b)=following.upgrade(){b.set_sensitive(i+1<items.len())}
    });
    render(0);
    let idx=pos.clone();let r=render.clone();
    prev.connect_clicked(move |_|{idx.set(idx.get().saturating_sub(1));r(idx.get())});
    next.connect_clicked(move |_|{pos.set(pos.get()+1);render(pos.get())});
    section
}
fn load_into(section:&gtk::Box,source:Source,id:&str){
    while let Some(w)=section.first_child(){section.remove(&w)}
    let spinner=gtk::Spinner::new();spinner.start();section.append(&spinner);
    let weak=section.downgrade();let id=id.to_owned();let request=id.clone();
    glib::MainContext::default().spawn_local(async move{
        let result=gio::spawn_blocking(move||fetch(source,&request)).await;
        let Some(section)=weak.upgrade() else{return};
        section.remove(&spinner);
        let content=match result{
            Ok(Ok(v))=>v,
            other=>{
                let message=match other{Ok(Err(e))=>e.to_string(),_=>"Consulta interrompida".into()};
                let error=adw::StatusPage::builder().icon_name("network-offline-symbolic").title("Projeto indisponível").description(message).build();
                let weak=section.downgrade();
                let b=crate::button("Tentar novamente",move||if let Some(s)=weak.upgrade(){load_into(&s,source,&id)});
                b.set_halign(gtk::Align::Center);error.set_child(Some(&b));section.append(&error);return
            }
        };
        let mut info=content.tags;
        if let Some(n)=content.downloads{info.insert(0,format!("{n} downloads"))}
        if !info.is_empty(){section.append(&label(&info.join("  ·  "),"dim-label"))}
        if !content.photos.is_empty(){section.append(&gallery(content.photos))}
        if !content.blocks.is_empty(){
            let article=gtk::Box::new(gtk::Orientation::Vertical,12);
            article.append(&label("Descrição","title-2"));
            for b in content.blocks{match b{
                Block::Photo(p)=>article.append(&figure(&p)),
                Block::Text(style,text)=>article.append(&label(&text,&style)),
            }}
            section.append(&article)
        }
    });
}
pub(super) fn show(ui:&Rc<Ui>,source:Source,target:&Target,p:Rc<Project>){
    let body=gtk::Box::new(gtk::Orientation::Vertical,20);margins(&body,18);
    let hero=gtk::Box::new(gtk::Orientation::Vertical,12);
    let identity=gtk::Box::new(gtk::Orientation::Horizontal,14);
    identity.append(&thumbnail(p.icon.as_deref(),64));
    let names=gtk::Box::new(gtk::Orientation::Vertical,3);
    names.set_valign(gtk::Align::Center);names.set_hexpand(true);
    names.append(&label(match source{Source::Modrinth=>"Modrinth",Source::CurseForge=>"CurseForge"},"dim-label"));
    names.append(&label(&p.name,"title-1"));identity.append(&names);hero.append(&identity);
    if !p.description.is_empty(){hero.append(&label(&p.description,"body"))}
    let install=gtk::Button::with_label("Escolher versão");install.add_css_class("suggested-action");
    install.set_halign(gtk::Align::Start);
    let u=Rc::downgrade(ui);let target=target.clone();let project=p.clone();
    install.connect_clicked(move|b|{
        let Some(ui)=u.upgrade()else{return};let t=target.clone();let p=project.clone();
        let b=b.clone();b.set_sensitive(false);
        glib::MainContext::default().spawn_local(async move{select(ui,source,t,p).await;b.set_sensitive(true)});
    });hero.append(&install);body.append(&hero);
    body.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    let content=gtk::Box::new(gtk::Orientation::Vertical,18);body.append(&content);
    ui.nav.push(&page("Projeto",&scroll(&body),None));load_into(&content,source,&p.id);
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn two_formats_same_article()->Result<()>{
        for (source,body) in [
            (Source::Modrinth,"## Fresh & Smooth\n\nCobblemon & shaders\n\n![Galeria](https://example.org/test.png)"),
            (Source::CurseForge,"<h2>Fresh &amp; Smooth</h2><p>Cobblemon &amp; shaders</p><img alt='Galeria' src='https://example.org/test.png'>")
        ]{
            let b=parse(body,source)?;
            assert!(b.iter().any(|x|matches!(x,Block::Text(s,t) if s=="title-3" && t=="Fresh & Smooth")));
            assert!(b.iter().any(|x|matches!(x,Block::Text(_,t) if t=="Cobblemon & shaders")));
            assert!(b.iter().any(|x|matches!(x,Block::Photo(p) if p.caption=="Galeria")));
        }
        Ok(())
    }
}
