//! Звук под рукой: устройства, шумодав, проверка микрофона и громкость людей.

use leptos::prelude::*;
use serde_json::json;
use tgd_shared::{AudioDevice, NoiseSuppression, Preset, VoiceStatus};

use crate::state::app;
use crate::widgets::{Glyph, Icon, IconButton, Slider, UserAvatar, fill, percent};

/// Строка списка устройств. Без `id` — «как в системе».
#[derive(Clone, PartialEq, Debug)]
struct Device {
    id: Option<String>,
    name: String,
    note: Option<String>,
}

fn device_options(devices: &[AudioDevice], chosen: Option<&str>) -> Vec<Device> {
    let system = devices.iter().find(|d| d.is_default).map(|d| d.name.clone());
    let mut options =
        vec![Device { id: None, name: "Как в системе".into(), note: system }];
    options.extend(devices.iter().map(|d| Device {
        id: Some(d.id.clone()),
        name: d.name.clone(),
        note: None,
    }));
    // Выбранное, но отключённое устройство не должно молча исчезнуть.
    if let Some(id) = chosen
        && devices.iter().all(|d| d.id != id)
    {
        options.push(Device {
            id: Some(id.into()),
            name: "Выбранное устройство отключено".into(),
            note: Some("Подключите его или нажмите на другое".into()),
        });
    }
    options
}

/// Список устройств: весь на виду, выбор одним нажатием.
#[component]
fn DeviceList(
    label: &'static str,
    #[prop(into)] devices: Signal<Vec<AudioDevice>>,
    #[prop(into)] chosen: Signal<Option<String>>,
    on_choose: impl Fn(Option<String>) + Copy + Send + Sync + 'static,
) -> impl IntoView {
    let options = Memo::new(move |_| device_options(&devices.get(), chosen.get().as_deref()));
    view! {
        <div class="devices" role="radiogroup" aria-label=label>
            {move || options.get().into_iter().map(|Device { id, name, note }| {
                let shown = id.clone();
                let selected = Memo::new(move |_| chosen.get() == shown);
                view! {
                    <button
                        type="button"
                        role="radio"
                        class:selected=selected
                        aria-checked=move || selected.get().to_string()
                        on:click=move |_| on_choose(id.clone())
                    >{name} {note.map(|note| view! { <small>{note}</small> })}</button>
                }
            }).collect_view()}
        </div>
    }
}

#[component]
pub fn Microphone() -> impl IntoView {
    let app = app();
    view! {
        <DeviceList
            label="Микрофон"
            devices=Signal::derive(move || app.devices.get().inputs)
            chosen=Signal::derive(move || app.settings.with(|s| s.audio.input.clone()))
            on_choose=move |id| app.change(|s| s.audio.input = id)
        />
    }
}

#[component]
pub fn Speakers() -> impl IntoView {
    let app = app();
    view! {
        <DeviceList
            label="Наушники и колонки"
            devices=Signal::derive(move || app.devices.get().outputs)
            chosen=Signal::derive(move || app.settings.with(|s| s.audio.output.clone()))
            on_choose=move |id| app.change(|s| s.audio.output = id)
        />
        <Slider
            label="Общая громкость"
            value=Signal::derive(move || app.settings.with(|s| s.audio.output_volume))
            min=0.0
            max=2.0
            step=0.05
            format=percent
            on_change=move |value| app.change(|s| s.audio.output_volume = value)
        />
    }
}

/// Все собеседники сразу, у каждого своя громкость.
#[component]
pub fn Mixer() -> impl IntoView {
    let app = app();
    let people = Memo::new(move |_| {
        app.voice.with(|v| {
            let here = v.status != VoiceStatus::Idle;
            let others = v.participants.iter().filter(|p| here && !p.me);
            others.map(|p| (p.user.clone(), p.screen.is_some())).collect::<Vec<_>>()
        })
    });
    view! {
        <Show when=move || people.with(|p| !p.is_empty())>
            <h3>"Громкость собеседников"</h3>
            <div class="mixer">
                <For each=move || people.get() key=|(user, live)| (user.id, *live) let:person>
                    {
                        let (user, live) = person;
                        let id = user.id;
                        view! {
                            <div class="mixer-person" class:speaking=move || app.speaking.with(|s| s.contains(&id))>
                                <UserAvatar user=user.clone() />
                                <PersonVolume id label=user.name />
                            </div>
                            {live.then(|| view! {
                                <div class="mixer-person">
                                    <span class="mixer-stream"><Glyph icon=Icon::Screen /></span>
                                    <PersonVolume id label="Звук стрима" stream=true />
                                </div>
                            })}
                        }
                    }
                </For>
            </div>
        </Show>
    }
}

/// Громкость одного человека. Голос и звук его стрима настраиваются отдельно.
#[component]
pub fn PersonVolume(
    id: i64,
    #[prop(into)] label: String,
    #[prop(optional)] stream: bool,
) -> impl IntoView {
    const MAX: f32 = 2.0;
    let app = app();
    let value = Memo::new(move |_| {
        app.settings.with(|s| {
            let volumes = if stream { &s.stream_volumes } else { &s.user_volumes };
            volumes.get(&id).copied().unwrap_or(1.0)
        })
    });
    let set = move |volume: f32| {
        app.settings.update(|s| {
            let volumes = if stream { &mut s.stream_volumes } else { &mut s.user_volumes };
            volumes.insert(id, volume);
        });
        let args = json!({ "userId": id, "volume": volume, "stream": stream });
        app.act("set_user_volume", args);
    };
    // После «не слышать» возвращается громкость, которая была.
    let before = StoredValue::new(1.0_f32);
    let silent = Signal::derive(move || value.get() == 0.0);
    let name = label.clone();
    view! {
        <div class="volume" on:click=|event| event.stop_propagation()>
            <span class="volume-name">{label}</span>
            <button
                type="button"
                class="volume-value"
                title="Вернуть 100 %"
                on:click=move |_| set(1.0)
            >{move || percent(value.get())}</button>
            <IconButton
                icon=Signal::derive(move || if silent.get() { Icon::SpeakerOff } else { Icon::Speaker })
                label=Signal::derive(move || if silent.get() { "Слышать" } else { "Не слышать" }.to_owned())
                active=silent
                class="off"
                on_press=move || {
                    let now = value.get_untracked();
                    if now == 0.0 {
                        set(before.get_value());
                    } else {
                        before.set_value(now);
                        set(0.0);
                    }
                }
            />
            <input
                type="range"
                aria-label=format!("Громкость: {name}")
                min="0"
                max=MAX
                step="0.05"
                style=move || fill(value.get(), 0.0, MAX)
                prop:value=move || value.get().to_string()
                on:input=move |event| {
                    if let Ok(volume) = event_target_value(&event).parse() {
                        set(volume);
                    }
                }
            />
        </div>
    }
}

/// Проверка микрофона: слышно себя после обработки, видно уровни до и после.
#[component]
pub fn MicTest() -> impl IntoView {
    let app = app();
    let active = RwSignal::new(false);
    on_cleanup(move || {
        if active.get_untracked() {
            app.act("mic_test", json!({ "active": false }));
        }
    });
    let meter = move |read: fn(tgd_shared::MicLevel) -> f32| {
        // Логарифмическая шкала: 60 дБ на всю ширину.
        let level = read(app.level.get()).max(1e-6);
        format!("width:{:.0}%", ((20.0 * level.log10() + 60.0) / 60.0).clamp(0.0, 1.0) * 100.0)
    };
    view! {
        <div class="mic-test field">
            <button class="secondary" on:click=move |_| {
                active.update(|a| *a = !*a);
                app.act("mic_test", json!({ "active": active.get_untracked() }));
            }>{move || if active.get() { "Закончить проверку" } else { "Проверить микрофон" }}</button>
            <div class="meters" class:open=move || app.level.get().open>
                <span>"До"</span><div class="meter"><i style=move || meter(|l| l.input)></i></div>
                <span>"После"</span><div class="meter"><i style=move || meter(|l| l.output)></i></div>
            </div>
            <Show when=move || active.get()>
                <small>"Говорите — вы услышите себя так, как слышат другие. Лучше в наушниках."</small>
            </Show>
        </div>
    }
}

#[component]
pub fn NoiseChoice() -> impl IntoView {
    let app = app();
    view! {
        <div class="segments">
            {NoiseSuppression::ALL.map(|noise| view! {
                <button
                    class:selected=move || app.settings.with(|s| s.audio.processing.noise == noise)
                    on:click=move |_| app.change(|s| s.audio.processing.noise = noise)
                >{noise.label()}</button>
            }).collect_view()}
        </div>
        <p class="hint">
            {move || app.settings.with(|s| s.audio.processing.noise.description())}
        </p>
    }
}

#[component]
pub fn PresetChips() -> impl IntoView {
    let app = app();
    view! {
        <div class="chips">
            {Preset::ALL.map(|preset| view! {
                <button
                    title=preset.description()
                    class:selected=move || app.settings.with(|s| s.audio.processing == preset.processing())
                    on:click=move |_| app.change(|s| s.audio.processing = preset.processing())
                >{preset.label()}</button>
            }).collect_view()}
            <For
                each=move || app.settings.get().audio.custom_presets
                key=|p| (p.name.clone(), format!("{:?}", p.processing))
                let:preset
            >
                {
                    let (shown, applied) = (preset.processing.clone(), preset.processing);
                    view! {
                        <button
                            class:selected=move || app.settings.with(|s| s.audio.processing == shown)
                            on:click=move |_| {
                                let processing = applied.clone();
                                app.change(|s| s.audio.processing = processing);
                            }
                        >{preset.name}</button>
                    }
                }
            </For>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unplugged_choice_stays_visible() {
        let device =
            |id: &str, is_default| AudioDevice { id: id.into(), name: id.into(), is_default };
        let list = [device("usb", true), device("hp", false)];
        let names =
            |chosen| device_options(&list, chosen).into_iter().map(|d| d.name).collect::<Vec<_>>();
        assert_eq!(names(Some("hp")), ["Как в системе", "usb", "hp"]);
        assert_eq!(device_options(&list, None)[0].note.as_deref(), Some("usb"));
        assert_eq!(names(Some("bt")).last().unwrap(), "Выбранное устройство отключено");
    }
}
