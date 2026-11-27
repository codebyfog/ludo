mod catalog;

mod mods;
mod modpack;
mod fabric;
mod auth;
mod settings;
mod game;
mod library;
mod net;

use adw::prelude::*;
use gtk::{gio, glib};
use library::Instance;
use std::{
    cell::{Cell, RefCell},
    fs, path::{Path, PathBuf},
    rc::Rc, sync::{Arc, mpsc},
    time::Duration,
};

struct Ui {
    win: adw::ApplicationWindow,
    nav: adw::NavigationView,
    home: gtk::Box,
    overlay: adw::ToastOverlay,
    root: RefCell<PathBuf>,
    local: PathBuf,
    busy: Cell<bool>,
    profile: RefCell<Option<Arc<auth::Profile>>>,
    status: gtk::Label,
}
fn margins(w: &impl IsA<gtk::Widget>, v: i32) {
    w.set_margin_start(v);
    w.set_margin_end(v);
    w.set_margin_top(v);
    w.set_margin_bottom(v)
}
fn page(title: &str, content: &impl IsA<gtk::Widget>,
    end: Option<&gtk::Button>) -> adw::NavigationPage {
    let header = adw::HeaderBar::new();
    if let Some(b) = end { header.pack_end(b) }
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    toolbar.set_content(Some(content));
    adw::NavigationPage::new(&toolbar, title)
}
fn scroll(w: &impl IsA<gtk::Widget>) -> gtk::ScrolledWindow {
    let clamp = adw::Clamp::builder().maximum_size(680).child(w).build();
    gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).child(&clamp).vexpand(true).build()
}
fn button(label: &str, f: impl Fn() + 'static) -> gtk::Button {
    let b = gtk::Button::with_label(label);
    b.connect_clicked(move |_| f());
    b
}
fn title_row(title: &str, subtitle: &str) -> adw::ActionRow {
    let row=adw::ActionRow::new();
    row.set_use_markup(false);
    row.set_title(title);
    row.set_subtitle(subtitle);
    row
}
fn note(ui: &Ui, s: impl AsRef<str>) {
    ui.overlay.add_toast(adw::Toast::new(s.as_ref()))
}
fn folder(ui: &Ui, p: &Path) {
    if let Err(e) =
            gio::AppInfo::launch_default_for_uri(&gio::File::for_path(p).uri(),
                None::<&gio::AppLaunchContext>) {
        note(ui, e.to_string())
    }
}
fn action(ui: &Rc<Ui>, name: &str, accels: &[&str],
    f: impl Fn(&Rc<Ui>) + 'static) {
    let a = gio::SimpleAction::new(name, None);
    let weak = Rc::downgrade(ui);
    a.connect_activate(move |_, _| if let Some(u) = weak.upgrade() { f(&u) });
    ui.win.add_action(&a);
    ui.win.application().unwrap().set_accels_for_action(&format!("win.{name}"),
        accels);
}
fn refresh(u: &Rc<Ui>) {
    while let Some(w) = u.home.first_child() { u.home.remove(&w) }
    let root = u.root.borrow();
    let (items, errors) =
        match library::scan(&root) {
            Ok(v) => v,
            Err(e) => {
                let state =
                    adw::StatusPage::builder().icon_name("folder-symbolic").title("Pasta indisponível").description(e.to_string()).build();
                u.home.append(&state);
                return
            }
        };
    if !errors.is_empty() {
        let label =
            gtk::Label::new(Some(&format!("Instâncias com metadados inválidos: {}",errors.len())));
        label.set_tooltip_text(Some(&errors.join("\n")));
        label.set_wrap(true);
        u.home.append(&label)
    }
    if items.is_empty() {
        let local = *root == u.local;
        let state =
            adw::StatusPage::builder().icon_name("applications-games-symbolic").title("Nenhuma instância").description(if local
                        {
                        "Crie uma instância para escolher uma versão do Minecraft."
                    } else {
                        "Selecione uma pasta que contenha suas instâncias."
                    }).build();
        let b =
            gtk::Button::with_label(if local {
                    "Criar instância"
                } else { "Escolher pasta" });
        b.set_action_name(Some(if local { "win.new" } else { "win.folder" }));
        b.add_css_class("suggested-action");
        b.set_halign(gtk::Align::Center);
        state.set_child(Some(&b));
        u.home.append(&state);
        return
    }
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    for i in items {
        let row = title_row(&i.name, &format!("Minecraft {}",i.version));
        row.set_activatable(true);
        row.add_prefix(&gtk::Image::from_icon_name("applications-games-symbolic"));
        row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
        let weak = Rc::downgrade(u);
        row.connect_activated(move |_|
                if let Some(u) = weak.upgrade() { details(&u, i.clone()) });
        list.append(&row)
    }
    u.home.append(&list)
}
fn choose_path(dialog: gtk::FileChooserNative, accept: impl FnOnce(PathBuf) + 'static) {
    glib::MainContext::default().spawn_local(async move {
        if dialog.run_future().await == gtk::ResponseType::Accept
            && let Some(path) = dialog.file().and_then(|f| f.path()) {
            accept(path);
        }
        dialog.destroy();
    });
}
fn choose(u: &Rc<Ui>) {
    let dialog =
        gtk::FileChooserNative::new(Some("Pasta de instâncias"),
            Some(&u.win), gtk::FileChooserAction::SelectFolder, Some("Abrir"),
            Some("Cancelar"));
    let ui = u.clone();
    choose_path(dialog, move |p| {
        *ui.root.borrow_mut() = p;
        refresh(&ui);
    });
}
fn import_pack(u: &Rc<Ui>) {
    let dialog =
        gtk::FileChooserNative::new(Some("Importar modpack"), Some(&u.win),
            gtk::FileChooserAction::Open, Some("Importar"), Some("Cancelar"));
    let filter = gtk::FileFilter::new();
    filter.add_pattern("*.mrpack");
    filter.add_pattern("*.zip");
    filter.set_name(Some("Modpacks Modrinth e CurseForge"));
    dialog.add_filter(&filter);
    let ui = u.clone();
    choose_path(dialog, move |p| {
        let root = ui.local.clone();
        *ui.root.borrow_mut() = root.clone();
        refresh(&ui);
        let curse=p.extension().is_some_and(|v|v.eq_ignore_ascii_case("zip"));
        work(&ui, move |tx| {
            let update=|s| { let _ = tx.send(Event::Status(s)); };
            if curse{catalog::install_cf(&p,&root,update)?;}else{modpack::install(&p,&root,update)?;}
            let _=tx.send(Event::Installed(p.file_name().unwrap_or_default().to_string_lossy().into_owned()));
            Ok(None)
        });
    });
}
fn new_instance(u: &Rc<Ui>) {
    let body = gtk::Box::new(gtk::Orientation::Vertical, 16);
    margins(&body, 18);
    let fields = adw::PreferencesGroup::new();
    let name = adw::EntryRow::builder().title("Nome").build();
    let version =
        adw::EntryRow::builder().title("Versão do Minecraft").text("1.21.1").build();
    fields.add(&name);
    let catalog = gtk::Button::builder().icon_name("system-search-symbolic")
        .tooltip_text("Escolher no catálogo da Mojang").valign(gtk::Align::Center).build();
    catalog.add_css_class("flat");
    let entry = version.clone();
    let ui = u.clone();
    catalog.connect_clicked(move |b| {
        b.set_sensitive(false);
        let busy_button = b.clone();
        let entry = entry.clone();
        let ui = ui.clone();
        glib::MainContext::default().spawn_local(async move {
            let cache = glib::user_cache_dir().join("ludo");
            note(&ui, "Consultando o catálogo…");
            let versions = gio::spawn_blocking(move || game::versions(&cache)).await;
            busy_button.set_sensitive(true);
            let ids = match versions {
                Ok(Ok(ids)) => ids,
                Ok(Err(e)) => { note(&ui, e.to_string()); return; }
                Err(_) => { note(&ui, "Não foi possível carregar as versões."); return; }
            };
            if !entry.is_mapped() { return; }
            let choices: Vec<_> = ids.iter().map(String::as_str).collect();
            let dropdown = gtk::DropDown::from_strings(&choices);
            dropdown.set_enable_search(true);
            let dialog = adw::AlertDialog::builder().heading("Versão do Minecraft")
                .extra_child(&dropdown).build();
            dialog.add_response("cancel", "Cancelar");
            dialog.add_response("select", "Selecionar");
            dialog.set_response_appearance("select", adw::ResponseAppearance::Suggested);
            dialog.set_close_response("cancel");
            if dialog.choose_future(Some(&ui.win)).await == "select" {
                if let Some(id) = ids.get(dropdown.selected() as usize) { entry.set_text(id); }
            }
        });
    });
    version.add_suffix(&catalog);
    fields.add(&version);
    let loaders = gtk::StringList::new(&["Vanilla", "Fabric"]);
    let loader =
        adw::ComboRow::builder().title("Carregador").model(&loaders).build();
    let fabric =
        adw::EntryRow::builder().title("Versão do Fabric Loader").text("0.16.10").visible(false).build();
    let entry = fabric.clone();
    loader.connect_selected_notify(move |l|
            entry.set_visible(l.selected() == 1));
    fields.add(&loader);
    fields.add(&fabric);
    body.append(&fields);
    let desc =
        gtk::Label::new(Some("A instância será criada na biblioteca do Ludo."));
    desc.set_wrap(true);
    desc.set_xalign(0.0);
    body.append(&desc);
    let ui = u.clone();
    let b =
        button("Criar instância",
            move ||
                match library::create(&ui.local, &name.text(),
                        &version.text(),
                        (loader.selected() == 1).then_some(fabric.text().as_str()))
                    {
                    Ok(i) => {
                        ui.nav.pop();
                        *ui.root.borrow_mut() = ui.local.clone();
                        refresh(&ui);
                        details(&ui, i)
                    }
                    Err(e) => note(&ui, e.to_string()),
                });
    b.set_halign(gtk::Align::End);
    b.add_css_class("suggested-action");
    body.append(&b);
    u.nav.push(&page("Nova instância", &scroll(&body), None))
}
enum Event {
    Status(String),
    Installed(String),
    SignedIn(Arc<auth::Profile>),
    Done(anyhow::Result<Option<Arc<auth::Profile>>>),
}
fn work(u: &Rc<Ui>,
    f:
        impl FnOnce(mpsc::Sender<Event>)
        -> anyhow::Result<Option<Arc<auth::Profile>>> + Send + 'static) {
    if u.busy.replace(true) {
        note(u, "Aguarde a operação atual terminar.");
        return
    }
    u.status.set_text("Preparando…");
    u.status.set_visible(true);
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move ||
            {
                let result = f(tx.clone());
                let _ = tx.send(Event::Done(result));
            });
    let weak = Rc::downgrade(u);
    glib::timeout_add_local(Duration::from_millis(100),
        move ||
            {
                let Some(ui) =
                    weak.upgrade() else { return glib::ControlFlow::Break };
                loop {
                    match rx.try_recv() {
                        Ok(Event::Installed(name)) => note(&ui, format!("Instalação concluída · {name}")),
                        Ok(Event::Status(s)) => ui.status.set_text(&s),
                        Ok(Event::SignedIn(p)) =>
                            *ui.profile.borrow_mut() = Some(p),
                        Ok(Event::Done(r)) => {
                            ui.busy.set(false);
                            match r {
                                Ok(p) => {
                                    refresh(&ui);
                                    ui.status.set_visible(false);
                                    if let Some(p) = p {
                                        note(&ui, format!("Sessão iniciada como {}",p.name));
                                        *ui.profile.borrow_mut() = Some(p)
                                    }
                                }
                                Err(e) => { ui.status.set_text(&format!("{e:#}")); }
                            }
                            return glib::ControlFlow::Break
                        }
                        Err(mpsc::TryRecvError::Empty) => break,
                        Err(_) => {
                            ui.busy.set(false);
                            ui.status.set_text("A operação foi interrompida.");
                            return glib::ControlFlow::Break
                        }
                    }
                }
                glib::ControlFlow::Continue
            });
}
fn play(u: &Rc<Ui>, i: &Instance, demo: bool) {
    let profile = if demo { None } else { u.profile.borrow().clone() };
    let prefs = settings::Settings::load();
    if !demo && profile.is_none() && prefs.client.trim().is_empty() { account_route(u); return; }
    let inst = i.clone();
    let cache = glib::user_cache_dir().join("ludo");
    work(u,
        move |tx|
            {
                let update = |s| { let _ = tx.send(Event::Status(s)); };
                let profile =
                    if !demo && profile.is_none() {
                        Some(Arc::new(auth::login(&prefs.client, &update)?))
                    } else { profile };
                if let Some(p) = &profile {
                    let _ = tx.send(Event::SignedIn(p.clone()));
                }
                game::launch(&inst, &cache, profile.as_deref(), &update,
                        &prefs)?;
                Ok(None)
            })
}
fn account_route(ui:&Rc<Ui>) {
    let dialog=adw::AlertDialog::builder()
        .heading("Login indisponível")
        .body("Esta edição do Ludo ainda não inclui um registro Microsoft autorizado para Minecraft Java. Você pode jogar a demonstração.")
        .build();
    dialog.add_response("close","Fechar");
    dialog.set_close_response("close");
    dialog.present(Some(&ui.win));
}
fn details(u: &Rc<Ui>, i: Instance) {
    let body = gtk::Box::new(gtk::Orientation::Vertical, 20);
    margins(&body, 16);
    let head = adw::PreferencesGroup::builder().title("Componentes").build();
    for comp in &i.components { head.add(&title_row(comp, "")) }
    body.append(&head);
    if i.vanilla || i.fabric.is_some() {
        let ui=u.clone();let instance=i.clone();
        let primary=button("Jogar",move||play(&ui,&instance,false));
        primary.add_css_class("suggested-action");body.append(&primary);
        let u = u.clone();
        let i = i.clone();
        body.append(&button("Jogar demonstração",
                    move || play(&u, &i, true)))
    } else {
        let row=title_row("Execução indisponível","Esta instância usa componentes que o Ludo ainda não executa.");body.append(&row);
    }
    let group = adw::PreferencesGroup::builder().title("Arquivos").build();
    let row = title_row("Pasta da instância", &i.path.display().to_string());
    row.set_activatable(true);
    row.add_suffix(&gtk::Image::from_icon_name("folder-open-symbolic"));
    let ui = u.clone();
    let p = i.path.clone();
    row.connect_activated(move |_| folder(&ui, &p));
    group.add(&row);
    if !i.vanilla { group.add(&mods::link(u, &i)) }
    body.append(&group);
    u.nav.push(&page(&i.name, &scroll(&body), None))
}
fn activate(app: &adw::Application) {
    if let Some(win) = app.active_window() { win.present(); return }
    let local = glib::user_data_dir().join("ludo/instances");
    let _ = fs::create_dir_all(&local);
    let win =
        adw::ApplicationWindow::builder().application(app).title("Ludo").default_width(680).default_height(540).build();
    let header = adw::HeaderBar::new();
    let discover=gtk::Button::builder().icon_name("system-search-symbolic").tooltip_text("Explorar modpacks").action_name("win.explore").build();
    header.pack_start(&discover);
    let menu = gio::Menu::new();
    for (label, a) in
        [("Nova instância", "new"),
                ("Explorar modpacks", "explore"),
                ("Importar modpack local…", "import"),
                ("Abrir pasta de instâncias…", "folder"),
                ("Biblioteca do Ludo", "local"), ("Atualizar", "refresh"),
                ("Entrar com Microsoft", "login"),
                ("Encerrar sessão", "logout"), ("Preferências", "settings")]
        {
        menu.append(Some(label), Some(&format!("win.{a}")))
    }
    let more =
        gtk::MenuButton::builder().icon_name("open-menu-symbolic").menu_model(&menu).tooltip_text("Menu principal").build();
    header.pack_end(&more);
    let add =
        gtk::Button::builder().icon_name("list-add-symbolic").tooltip_text("Nova instância").action_name("win.new").build();
    header.pack_start(&add);
    let home = gtk::Box::new(gtk::Orientation::Vertical, 12);
    margins(&home, 16);
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    toolbar.set_content(Some(&scroll(&home)));
    let nav = adw::NavigationView::new();
    nav.add(&adw::NavigationPage::new(&toolbar, "Instâncias"));
    let shell = gtk::Box::new(gtk::Orientation::Vertical, 0);
    nav.set_vexpand(true);
    shell.append(&nav);
    let status = gtk::Label::new(None);
    status.set_selectable(true);
    status.set_wrap(true);
    status.set_xalign(0.0);
    margins(&status, 12);
    status.set_visible(false);
    shell.append(&status);
    let overlay = adw::ToastOverlay::new();
    overlay.set_child(Some(&shell));
    win.set_content(Some(&overlay));
    let u =
        Rc::new(Ui {
                win: win.clone(),
                nav,
                home,
                overlay,
                status,
                local: local.clone(),
                root: RefCell::new(local),
                busy: Cell::new(false),
                profile: RefCell::new(None),
            });
    action(&u, "new", &["<Control>n"],
        |u|
            {
                u.nav.pop_to_page(&u.nav.navigation_stack().item(0).unwrap().downcast::<adw::NavigationPage>().unwrap());
                new_instance(u)
            });
    action(&u, "folder", &["<Control>o"],
        |u|
            {
                u.nav.pop_to_page(&u.nav.navigation_stack().item(0).unwrap().downcast::<adw::NavigationPage>().unwrap());
                choose(u)
            });
    action(&u, "local", &[],
        |u| { *u.root.borrow_mut() = u.local.clone(); refresh(u) });
    action(&u, "explore", &["<Control>e"], |u|catalog::show(u,catalog::Target::Packs));
    action(&u, "import", &[], import_pack);
    action(&u, "refresh", &["F5"], refresh);
    action(&u, "settings", &[], settings::show);
    action(&u, "login", &["<Control>l"],
        |u|
            {
                let prefs = settings::Settings::load();
                if prefs.client.trim().is_empty(){account_route(u);return}
                work(u,
                    move |tx|
                        Ok(Some(Arc::new(auth::login(&prefs.client,
                                            &|s| { let _ = tx.send(Event::Status(s)); })?))))
            });
    action(&u, "logout", &[],
        |u|
            {
                if u.busy.get() {
                    note(u, "Aguarde a operação atual terminar.");
                    return
                }
                u.profile.borrow_mut().take();
                note(u, "Sessão encerrada")
            });
    action(&u, "close", &["<Control>w", "<Control>q"], |u| u.win.close());
    refresh(&u);
    // Keep callback state for exactly the window's lifetime.
    let owner = RefCell::new(Some(u));
    win.connect_close_request(move |_|
            { owner.borrow_mut().take(); glib::Propagation::Proceed });
    win.present()
}
fn main() -> glib::ExitCode {
    let app =
        adw::Application::builder().application_id("dev.ludo.Launcher").build();
    app.connect_activate(activate);
    app.run()
}
