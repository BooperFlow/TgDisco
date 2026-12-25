//! Полоса серверов слева: порядок, папки как в Discord и архив.

use leptos::prelude::*;
use tgd_shared::{Overview, Server, ServerFolder, Settings};
use wasm_bindgen::JsCast;
use web_sys::DragEvent;

use crate::state::{Dialog, Place, Target, app};
use crate::widgets::{Avatar, Badge, Glyph, Icon, Unread};

#[derive(Clone, PartialEq)]
pub enum Item {
    Server(Server),
    Folder(ServerFolder, Vec<Server>),
}

/// Раскладывает серверы: свой порядок, если он задан, и папки на месте первого своего сервера.
pub fn arrange(overview: &Overview, settings: &Settings) -> Vec<Item> {
    let mut servers: Vec<&Server> = overview.servers.iter().filter(|s| !s.archived).collect();
    let position = |id: i64| settings.server_order.iter().position(|known| *known == id);
    // Новые серверы встают первыми, остальные — туда, куда их поставили.
    servers.sort_by_key(|server| position(server.id).map_or(0, |place| place + 1));
    let folder_of = |id: i64| settings.folders.iter().find(|f| f.servers.contains(&id));
    let mut items = Vec::new();
    let mut shown = Vec::new();
    for server in &servers {
        let Some(folder) = folder_of(server.id) else {
            items.push(Item::Server((*server).clone()));
            continue;
        };
        if !shown.contains(&folder.id) {
            shown.push(folder.id);
            let inside =
                folder.servers.iter().filter_map(|id| servers.iter().find(|s| s.id == *id));
            items.push(Item::Folder(folder.clone(), inside.map(|s| (*s).clone()).collect()));
        }
    }
    items
}

/// Убирает сервер из его папки; папка из одного сервера Discord тоже распускает.
pub fn take_out(folders: &mut Vec<ServerFolder>, server: i64) {
    for folder in folders.iter_mut() {
        folder.servers.retain(|id| *id != server);
    }
    folders.retain(|folder| !folder.servers.is_empty());
}

pub fn put_in(folders: &mut Vec<ServerFolder>, server: i64, folder: u32) {
    if folders.iter().any(|f| f.id == folder && f.servers.contains(&server)) {
        return;
    }
    if let Some(target) = folders.iter_mut().find(|f| f.id == folder) {
        target.servers.push(server);
    }
    for other in folders.iter_mut().filter(|f| f.id != folder) {
        other.servers.retain(|id| *id != server);
    }
    folders.retain(|folder| !folder.servers.is_empty());
}

/// Новая папка из перечисленных серверов; возвращает её номер.
pub fn create(folders: &mut Vec<ServerFolder>, servers: &[i64]) -> u32 {
    for server in servers {
        take_out(folders, *server);
    }
    let id = folders.iter().map(|f| f.id).max().unwrap_or(0) + 1;
    folders.push(ServerFolder {
        id,
        name: String::new(),
        hue: (id * 67 % 360) as u16,
        open: true,
        servers: servers.to_vec(),
    });
    id
}

/// Ставит сервер рядом с другим: до или после.
pub fn move_near(settings: &mut Settings, shown: &[i64], server: i64, near: i64, after: bool) {
    if server == near {
        return;
    }
    let folder = settings.folders.iter().find(|f| f.servers.contains(&near)).map(|f| f.id);
    let insert = |list: &mut Vec<i64>| {
        list.retain(|id| *id != server);
        let place =
            list.iter().position(|id| *id == near).map_or(list.len(), |p| p + usize::from(after));
        list.insert(place, server);
    };
    match folder {
        Some(folder) => {
            put_in(&mut settings.folders, server, folder);
            if let Some(folder) = settings.folders.iter_mut().find(|f| f.id == folder) {
                insert(&mut folder.servers);
            }
        }
        None => take_out(&mut settings.folders, server),
    }
    let mut order = shown.to_vec();
    insert(&mut order);
    settings.server_order = order;
}

/// Куда упадёт сервер, если отпустить его здесь.
#[derive(Clone, Copy, PartialEq)]
enum Drop {
    Before,
    Inside,
    After,
}

#[component]
pub fn Rail() -> impl IntoView {
    let app = app();
    let unread = Memo::new(move |_| {
        app.overview.with(|o| {
            o.directs.iter().filter(|d| !d.muted && !d.archived).map(|d| d.unread).sum::<i32>()
        })
    });
    let items = Memo::new(move |_| {
        app.overview.with(|overview| app.settings.with(|settings| arrange(overview, settings)))
    });
    let archived = Memo::new(move |_| {
        app.overview
            .with(|o| o.servers.iter().any(|s| s.archived) || o.directs.iter().any(|d| d.archived))
    });
    let dragged = RwSignal::new(None::<i64>);
    view! {
        <nav class="rail" aria-label="Серверы">
            <button
                class="rail-item home"
                class:unread=move || { unread.get() > 0 }
                class:selected=move || app.place.get() == Place::Home
                title="Личные сообщения"
                on:click=move |_| app.go(Place::Home)
            >
                <Glyph icon=Icon::Chat />
                {move || view! { <Unread count=unread.get() /> }}
            </button>
            <hr />
            <For each=move || items.get() key=item_key let:item>
                {match item {
                    Item::Server(server) => view! { <ServerButton server dragged /> }.into_any(),
                    Item::Folder(folder, servers) => {
                        view! { <Folder folder servers dragged /> }.into_any()
                    }
                }}
            </For>
            <button
                class="rail-item add"
                title="Добавить сервер"
                on:click=move |_| app.dialog.set(Some(Dialog::AddServer))
            >
                <Glyph icon=Icon::Plus />
            </button>
            <Show when=move || archived.get()>
                <button
                    class="rail-item add"
                    class:selected=move || app.place.get() == Place::Archive
                    title="Архив"
                    on:click=move |_| app.go(Place::Archive)
                >
                    <Glyph icon=Icon::Archive />
                </button>
            </Show>
        </nav>
    }
}

fn server_key(server: &Server) -> String {
    let s = server;
    format!(
        "{}/{}/{}/{}/{:?}/{}/{}",
        s.id,
        s.title,
        s.unread > 0,
        s.mentions,
        s.avatar,
        s.call_active,
        s.muted
    )
}

fn item_key(item: &Item) -> String {
    match item {
        Item::Server(server) => server_key(server),
        Item::Folder(folder, servers) => {
            let inside: Vec<String> = servers.iter().map(server_key).collect();
            format!(
                "f{}/{}/{}/{}/{}",
                folder.id,
                folder.name,
                folder.hue,
                folder.open,
                inside.join(";")
            )
        }
    }
}

fn drop_place(event: &DragEvent) -> Drop {
    let target = event.current_target().and_then(|t| t.dyn_into::<web_sys::Element>().ok());
    let Some(area) = target.map(|t| t.get_bounding_client_rect()) else { return Drop::Inside };
    match (f64::from(event.client_y()) - area.top()) / area.height().max(1.0) {
        part if part < 0.25 => Drop::Before,
        part if part > 0.75 => Drop::After,
        _ => Drop::Inside,
    }
}

#[component]
pub fn ServerButton(server: Server, dragged: RwSignal<Option<i64>>) -> impl IntoView {
    let app = app();
    let id = server.id;
    let place = Place::Server(id);
    let hovered = RwSignal::new(None::<Drop>);
    let drop = move |event: DragEvent| {
        let place = drop_place(&event);
        hovered.set(None);
        let Some(moved) = dragged.get_untracked().filter(|moved| *moved != id) else { return };
        event.prevent_default();
        event.stop_propagation();
        let shown: Vec<i64> = app.overview.with_untracked(|overview| {
            let settings = app.settings.get_untracked();
            arrange(overview, &settings)
                .into_iter()
                .flat_map(|item| match item {
                    Item::Server(server) => vec![server.id],
                    Item::Folder(_, servers) => servers.iter().map(|s| s.id).collect(),
                })
                .collect()
        });
        app.change(move |settings| match place {
            Drop::Inside => {
                let folder =
                    settings.folders.iter().find(|f| f.servers.contains(&id)).map(|f| f.id);
                match folder {
                    Some(folder) => put_in(&mut settings.folders, moved, folder),
                    None => drop_together(settings, id, moved),
                }
            }
            near => move_near(settings, &shown, moved, id, near == Drop::After),
        });
    };
    view! {
        <button
            class="rail-item"
            class:selected=move || app.place.get() == place
            class:unread={server.unread > 0 && !server.muted}
            class:muted=server.muted
            class:drop-before=move || hovered.get() == Some(Drop::Before)
            class:drop-inside=move || hovered.get() == Some(Drop::Inside)
            class:drop-after=move || hovered.get() == Some(Drop::After)
            title=server.title.clone()
            draggable=move || (!app.platform.with(|p| p.mobile)).to_string()
            on:click=move |_| app.go(place)
            on:dblclick=move |_| app.dialog.set(Some(Dialog::Group(id)))
            on:contextmenu=move |event| app.show_menu(&event, Target::Server(id))
            on:dragstart=move |event: DragEvent| {
                dragged.set(Some(id));
                // Без данных Firefox и WebKit перетаскивание не начинают.
                if let Some(transfer) = event.data_transfer() {
                    let _ = transfer.set_data("text/plain", "");
                }
            }
            on:dragend=move |_| {
                dragged.set(None);
            }
            on:dragover=move |event: DragEvent| {
                if dragged.get_untracked().is_some_and(|moved| moved != id) {
                    event.prevent_default();
                    event.stop_propagation();
                    hovered.set(Some(drop_place(&event)));
                }
            }
            on:dragleave=move |_| hovered.set(None)
            on:drop=drop
        >
            <Avatar id=server.id name=server.title.clone() key=server.avatar.clone() />
            <Badge count=server.mentions />
            {server.call_active.then(|| view! {
                <span class="live-mark" title="Идёт голосовой чат"><Glyph icon=Icon::Speaker /></span>
            })}
        </button>
    }
}

fn drop_together(settings: &mut Settings, first: i64, second: i64) {
    create(&mut settings.folders, &[first, second]);
}

#[component]
fn Folder(
    folder: ServerFolder,
    servers: Vec<Server>,
    dragged: RwSignal<Option<i64>>,
) -> impl IntoView {
    let app = app();
    let id = folder.id;
    let title = match folder.name.is_empty() {
        true => servers.iter().map(|s| s.title.as_str()).collect::<Vec<_>>().join(", "),
        false => folder.name.clone(),
    };
    let unread = servers.iter().any(|s| s.unread > 0 && !s.muted);
    let mentions = servers.iter().map(|s| s.mentions).sum::<i32>();
    let ids: Vec<i64> = servers.iter().map(|s| s.id).collect();
    let hovered = RwSignal::new(false);
    let toggle = move |_| {
        app.change(|s| {
            s.folders.iter_mut().filter(|f| f.id == id).for_each(|f| f.open = !f.open);
        });
    };
    let small = servers.iter().take(4).cloned().collect::<Vec<_>>();
    view! {
        <div class="folder" class:open=folder.open style=format!("--hue:{}", folder.hue)>
            <button
                class="rail-item folder-button"
                class:unread={unread && !folder.open}
                class:drop-inside=move || hovered.get()
                class:selected=move || {
                    !folder.open && matches!(app.place.get(), Place::Server(id) if ids.contains(&id))
                }
                title=title
                aria-expanded=folder.open.to_string()
                on:click=toggle
                on:contextmenu=move |event| app.show_menu(&event, Target::Folder(id))
                on:dragover=move |event: DragEvent| {
                    if dragged.get_untracked().is_some() {
                        event.prevent_default();
                        hovered.set(true);
                    }
                }
                on:dragleave=move |_| hovered.set(false)
                on:drop=move |event: DragEvent| {
                    hovered.set(false);
                    if let Some(moved) = dragged.get_untracked() {
                        event.prevent_default();
                        app.change(|s| put_in(&mut s.folders, moved, id));
                    }
                }
            >
                {if folder.open {
                    view! { <Glyph icon=Icon::Folder /> }.into_any()
                } else {
                    view! {
                        <span class="folder-grid">
                            {small.into_iter().map(|s| view! {
                                <Avatar id=s.id name=s.title key=s.avatar />
                            }).collect_view()}
                        </span>
                    }.into_any()
                }}
                {(!folder.open).then(|| view! { <Badge count=mentions /> })}
            </button>
            {folder.open.then(|| servers.into_iter().map(|server| view! {
                <ServerButton server dragged />
            }).collect_view())}
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn overview(ids: &[i64]) -> Overview {
        let servers = ids
            .iter()
            .map(|id| Server {
                id: *id,
                title: id.to_string(),
                avatar: None,
                unread: 0,
                mentions: 0,
                forum: false,
                can_manage: false,
                call_active: false,
                muted: false,
                archived: *id == 9,
                last_id: 0,
            })
            .collect();
        Overview { servers, directs: Vec::new() }
    }

    fn shape(settings: &Settings, ids: &[i64]) -> String {
        let show = |servers: &[Server]| {
            servers.iter().map(|s| s.id.to_string()).collect::<Vec<_>>().join("+")
        };
        arrange(&overview(ids), settings)
            .iter()
            .map(|item| match item {
                Item::Server(server) => server.id.to_string(),
                Item::Folder(_, servers) => format!("[{}]", show(servers)),
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn folders_stand_where_their_first_server_was() {
        let mut settings = Settings::default();
        assert_eq!(shape(&settings, &[1, 2, 3, 9]), "1 2 3", "архив не показывается");
        create(&mut settings.folders, &[2, 3]);
        assert_eq!(shape(&settings, &[1, 2, 3, 4]), "1 [2+3] 4");
        let folder = settings.folders[0].id;
        put_in(&mut settings.folders, 1, folder);
        assert_eq!(shape(&settings, &[1, 2, 3, 4]), "[2+3+1] 4");
        for server in [1, 2, 3] {
            take_out(&mut settings.folders, server);
        }
        assert!(settings.folders.is_empty(), "пустая папка исчезает");
    }

    #[test]
    fn servers_stay_where_they_were_put() {
        let mut settings = Settings::default();
        move_near(&mut settings, &[1, 2, 3], 3, 1, false);
        assert_eq!(shape(&settings, &[1, 2, 3]), "3 1 2");
        assert_eq!(shape(&settings, &[2, 1, 3]), "3 1 2", "новые сообщения порядок не меняют");
        assert_eq!(shape(&settings, &[2, 1, 7, 3]), "7 3 1 2", "новый сервер — сверху");
        create(&mut settings.folders, &[1, 2]);
        move_near(&mut settings, &[3, 1, 2], 3, 1, true);
        assert_eq!(shape(&settings, &[1, 2, 3]), "[1+3+2]", "внутрь папки, между серверами");
        move_near(&mut settings, &[1, 3, 2, 4], 1, 4, true);
        assert_eq!(shape(&settings, &[1, 2, 3, 4]), "[3+2] 4 1", "и обратно наружу");
    }
}
