//! Accounts in the browser: signing in, linking a player, the account menu,
//! what administrators set, and the walk through using a shipyard in the game.

use crate::api;
use crate::work::Ctx;
use leptos::prelude::*;
use leptos::task::spawn_local;
use yard_core::api::{AccessSettings, AdminView, GameYard, Me, YardState};

/// Who is signed in, for every part of the page. None until the server has said.
#[derive(Clone, Copy)]
pub struct Account(pub RwSignal<Option<Me>>);

impl Account {
    pub fn get() -> Option<Me> {
        use_context::<Account>().and_then(|a| a.0.get())
    }

    fn refresh(self) {
        spawn_local(async move {
            if let Ok(me) = api::me().await {
                self.0.set(Some(me));
            }
        });
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Stage {
    Asking,
    /// Nobody is signed in.
    Out,
    /// Signed in, but no player of the game is linked yet.
    Unlinked,
    In,
}

/// The whole page: the shipyard, or what stands before it.
#[component]
pub fn Gate() -> impl IntoView {
    let account = Account(RwSignal::new(None));
    provide_context(account);
    account.refresh();
    // What the administrators set, the faction and being in the game can
    // change under the page.
    let _ = set_interval_with_handle(move || account.refresh(), std::time::Duration::from_secs(15));
    // Only a change of stage redraws: the shipyard must not start over
    // because the player's faction changed.
    let stage = Memo::new(move |_| match account.0.get() {
        None => Stage::Asking,
        Some(me) if !me.auth || (me.signed_in && me.player.is_some()) => Stage::In,
        Some(me) if me.signed_in => Stage::Unlinked,
        Some(_) => Stage::Out,
    });
    view! {
        {move || match stage.get() {
            Stage::Asking => view! { <div class="signin-back"><p class="empty">"Loading..."</p></div> }.into_any(),
            Stage::Out => view! { <SignIn account/> }.into_any(),
            Stage::Unlinked => view! { <LinkPlayer account/> }.into_any(),
            Stage::In => view! { <crate::Shipyard/> }.into_any(),
        }}
    }
}

#[component]
fn SignIn(account: Account) -> impl IntoView {
    let (name, password, email) = (RwSignal::new(String::new()), RwSignal::new(String::new()), RwSignal::new(String::new()));
    let note = RwSignal::new((false, String::new()));
    let busy = RwSignal::new(false);
    let mail = move || account.0.get().is_some_and(|me| me.mail);
    // A code to type in the game: the game's chat gives no way to open or
    // copy a link, so the page asks for a few letters typed there instead.
    let page_code = RwSignal::new(None::<yard_core::api::LinkCode>);
    let new_code = move || {
        spawn_local(async move {
            match api::page_code().await {
                Ok(got) => page_code.set(Some(got)),
                Err(why) => note.set((true, why)),
            }
        });
    };
    new_code();
    let watch = set_interval_with_handle(
        move || {
            let Some(secret) = page_code.with_untracked(|c| c.as_ref().and_then(|c| c.secret.clone())) else { return };
            spawn_local(async move {
                match api::claim(&secret).await {
                    Ok(Some(me)) => account.0.set(Some(me)),
                    Ok(None) => {}
                    // Too old, or the shipyard was restarted: a new one, unless one came meanwhile.
                    Err(_) => {
                        if page_code.with_untracked(|c| c.as_ref().and_then(|c| c.secret.as_deref()) == Some(secret.as_str())) {
                            new_code();
                        }
                    }
                }
            });
        },
        std::time::Duration::from_secs(2),
    );
    on_cleanup(move || {
        if let Ok(handle) = watch {
            handle.clear();
        }
    });
    let sign_in = move || {
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        spawn_local(async move {
            match api::login(&name.get_untracked(), &password.get_untracked()).await {
                Ok(me) => account.0.set(Some(me)),
                Err(why) => note.set((true, why)),
            }
            busy.set(false);
        });
    };
    let send_link = move || {
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        spawn_local(async move {
            match api::email_link(&email.get_untracked()).await {
                Ok(()) => note.set((false, "If that address can be written to, a link is on its way. It works once, for 15 minutes.".into())),
                Err(why) => note.set((true, why)),
            }
            busy.set(false);
        });
    };
    view! {
        <div class="signin-back">
            <div class="signin">
                <h1><img class="logo" src="/logo.svg" alt="" width="28" height="28"/>" Shipyard"</h1>
                <p class="empty">"Design ships for the game in your browser. Your account is your player in the game."</p>
                <h2>"From the game"</h2>
                <ol class="steps">
                    <li>"Join the game server."</li>
                    <li>"Type this in the chat:"
                        <div class="code">"/shipyard link " {move || page_code.get().map(|c| c.code).unwrap_or_else(|| "...".into())}</div>
                    </li>
                    <li>"This page signs you in by itself a moment later. Then you can set a password for next time."</li>
                </ol>
                <p class="empty note">"The code is for this browser only and works once. Type only a code that your own browser shows you."</p>
                <h2>"With a password"</h2>
                <form on:submit=move |ev| { ev.prevent_default(); sign_in() }>
                    <input type="text" placeholder="Player name or email" autocomplete="username"
                           prop:value=move || name.get() on:input=move |ev| name.set(event_target_value(&ev))/>
                    <input type="password" placeholder="Password" autocomplete="current-password"
                           prop:value=move || password.get() on:input=move |ev| password.set(event_target_value(&ev))/>
                    <button class="current" type="submit" disabled=move || busy.get()>"Sign in"</button>
                </form>
                <Show when=mail>
                    <h2>"With an email link"</h2>
                    <form on:submit=move |ev| { ev.prevent_default(); send_link() }>
                        <input type="email" placeholder="you@example.com" autocomplete="email"
                               prop:value=move || email.get() on:input=move |ev| email.set(event_target_value(&ev))/>
                        <button type="submit" disabled=move || busy.get()>"Send me a link"</button>
                    </form>
                    <p class="empty note">"A new address gets an account, which you then link to your player with a code typed in the game."</p>
                </Show>
                <p class="note" class:warning=move || note.get().0>{move || note.get().1}</p>
            </div>
        </div>
    }
}

/// Signed in by email, with no player yet: a code to type in the game.
#[component]
fn LinkPlayer(account: Account) -> impl IntoView {
    let code = RwSignal::new(String::new());
    let note = RwSignal::new(String::new());
    let fetch = move || {
        spawn_local(async move {
            match api::link_code().await {
                Ok(got) => {
                    code.set(got.code);
                    note.set(format!("The code works once, for {} minutes.", got.minutes));
                }
                Err(why) => note.set(why),
            }
        });
    };
    fetch();
    // The page moves on by itself once the game has said who typed the code.
    let watch = set_interval_with_handle(move || account.refresh(), std::time::Duration::from_secs(3));
    on_cleanup(move || {
        if let Ok(handle) = watch {
            handle.clear();
        }
    });
    let sign_out = move |_| {
        spawn_local(async move {
            let _ = api::logout().await;
            account.refresh();
        });
    };
    view! {
        <div class="signin-back">
            <div class="signin">
                <h1>"One more step"</h1>
                <p>"Signed in as " <strong>{move || account.0.get().and_then(|me| me.email).unwrap_or_default()}</strong> ". The shipyard works with your player in the game, so say which one you are:"</p>
                <ol class="steps">
                    <li>"Join the game server."</li>
                    <li>"Type this in the chat:"
                        <div class="code">"/shipyard link " {move || code.get()}</div>
                    </li>
                    <li>"This page goes on by itself once the game has passed it on."</li>
                </ol>
                <p class="empty note">{move || note.get()}</p>
                <div class="row">
                    <button on:click=move |_| fetch()>"New code"</button>
                    <button on:click=sign_out>"Sign out"</button>
                </div>
            </div>
        </div>
    }
}

/// The bar's button for the signed-in player, where the shipyard has accounts.
#[component]
pub fn AccountMenu() -> impl IntoView {
    let Some(account) = use_context::<Account>() else { return ().into_any() };
    let open = RwSignal::new(false);
    let administering = RwSignal::new(false);
    let (password, email) = (RwSignal::new(String::new()), RwSignal::new(String::new()));
    let note = RwSignal::new((false, String::new()));
    let me = move || account.0.get().unwrap_or_default();
    let set_password = move || {
        spawn_local(async move {
            match api::set_password(&password.get_untracked()).await {
                Ok(()) => {
                    password.set(String::new());
                    note.set((false, "The password is set. Sign in with your player name and it.".into()));
                    account.refresh();
                }
                Err(why) => note.set((true, why)),
            }
        });
    };
    let add_email = move || {
        spawn_local(async move {
            match api::add_email(&email.get_untracked()).await {
                Ok(()) => note.set((false, "A link is on its way to that address; open it to confirm.".into())),
                Err(why) => note.set((true, why)),
            }
        });
    };
    let sign_out = move |_| {
        spawn_local(async move {
            let _ = api::logout().await;
            // Everything on the page was this player's: start clean.
            let _ = window().location().set_href("/");
        });
    };
    view! {
        <Show when=move || me().auth>
            <div class="menu-back" class:hidden=move || !open.get() on:click=move |_| open.set(false)></div>
            <div class="menu account">
                <button class="ghost" class:current=move || open.get() title="Your account" on:click=move |_| { note.set((false, String::new())); open.update(|o| *o = !*o) }>
                    {move || me().player.unwrap_or_else(|| "Account".into())}
                    <span class="dot-online" class:on=move || me().online title=move || if me().online { "In the game now" } else { "Not in the game now" }></span>
                </button>
                <div class="menu-pop right" class:hidden=move || !open.get()>
                    <div>
                        <strong>{move || me().player.unwrap_or_default()}</strong>
                        {move || me().admin.then_some(" (administrator)")}
                        <div class="empty">{move || match me().faction { Some(f) => format!("Faction: {f}"), None => "In no faction: only your own designs are shared with you.".into() }}</div>
                        <div class="empty">{move || me().email.map(|e| format!("Email: {e}"))}</div>
                    </div>
                    <div class="menu-rule"></div>
                    <form on:submit=move |ev| { ev.prevent_default(); set_password() }>
                        <input class="name" type="password" autocomplete="new-password"
                               placeholder=move || if me().has_password { "A new password" } else { "Set a password" }
                               prop:value=move || password.get() on:input=move |ev| password.set(event_target_value(&ev))/>
                        <button type="submit">{move || if me().has_password { "Change the password" } else { "Set the password" }}</button>
                    </form>
                    <Show when=move || me().mail && me().email.is_none()>
                        <form on:submit=move |ev| { ev.prevent_default(); add_email() }>
                            <input class="name" type="email" placeholder="Add an email address" autocomplete="email"
                                   prop:value=move || email.get() on:input=move |ev| email.set(event_target_value(&ev))/>
                            <button type="submit">"Send the confirming link"</button>
                        </form>
                    </Show>
                    <p class="note" class:warning=move || note.get().0 class:hidden=move || note.get().1.is_empty()>{move || note.get().1}</p>
                    <div class="menu-rule"></div>
                    <Show when=move || me().admin>
                        <button on:click=move |_| { open.set(false); administering.set(true) }>"Players and access..."</button>
                    </Show>
                    <button on:click=sign_out>"Sign out"</button>
                </div>
            </div>
            <Show when=move || administering.get()>
                <Administration open=administering/>
            </Show>
        </Show>
    }
    .into_any()
}

/// What players may see and do, and who has an account: for administrators.
#[component]
fn Administration(open: RwSignal<bool>) -> impl IntoView {
    let view_of = RwSignal::new(None::<AdminView>);
    let note = RwSignal::new(String::new());
    let load = move || {
        spawn_local(async move {
            match api::admin_view().await {
                Ok(got) => view_of.set(Some(got)),
                Err(why) => note.set(why),
            }
        });
    };
    load();
    // Each switch saves as it is flipped.
    let flip = move |change: fn(&mut AccessSettings, bool), on: bool| {
        let Some(mut settings) = view_of.with_untracked(|v| v.as_ref().map(|v| v.settings.clone())) else { return };
        change(&mut settings, on);
        spawn_local(async move {
            match api::admin_settings(&settings).await {
                Ok(saved) => {
                    view_of.update(|v| {
                        if let Some(v) = v {
                            v.settings = saved;
                        }
                    });
                    note.set("Saved. It holds for everyone from now.".into());
                }
                Err(why) => note.set(why),
            }
        });
    };
    let switch = move |label: &'static str, title: &'static str, read: fn(&AccessSettings) -> bool, change: fn(&mut AccessSettings, bool)| {
        view! {
            <label class="check" title=title>
                <input type="checkbox" prop:checked=move || view_of.with(|v| v.as_ref().is_some_and(|v| read(&v.settings)))
                       on:change=move |ev| flip(change, event_target_checked(&ev))/>
                {label}
            </label>
        }
    };
    // The mail server's form: filled from what is set, once it is known.
    let (host, port, user, pass, from, test_to) = (RwSignal::new(String::new()), RwSignal::new(String::new()), RwSignal::new(String::new()), RwSignal::new(String::new()), RwSignal::new(String::new()), RwSignal::new(String::new()));
    let mail_note = RwSignal::new((false, String::new()));
    let filled = StoredValue::new(false);
    let fill = move |m: &yard_core::api::MailView| {
        host.set(m.host.clone());
        port.set(m.port.to_string());
        user.set(m.user.clone());
        from.set(m.from.clone());
        pass.set(String::new());
    };
    Effect::new(move |_| {
        if let Some(m) = view_of.with(|v| v.as_ref().map(|v| v.mail.clone())) {
            if !filled.get_value() {
                filled.set_value(true);
                fill(&m);
            }
        }
    });
    let took = move |got: Result<yard_core::api::MailView, String>, said: &'static str| match got {
        Ok(m) => {
            fill(&m);
            view_of.update(|v| {
                if let Some(v) = v {
                    v.mail = m;
                }
            });
            mail_note.set((false, said.into()));
        }
        Err(why) => mail_note.set((true, why)),
    };
    let save_mail = move || {
        let change = yard_core::api::MailChange { host: host.get_untracked(), port: port.get_untracked().trim().parse().unwrap_or(0), user: user.get_untracked(), password: pass.get_untracked(), from: from.get_untracked() };
        spawn_local(async move { took(api::admin_mail(&change).await, "Saved. The sign-in page now offers a link by email. Send a test to see that mail leaves.") });
    };
    let mail_off = move || spawn_local(async move { took(api::admin_mail_off().await, "The mail server set here is forgotten.") });
    let test_mail = move || {
        mail_note.set((false, "Sending...".into()));
        spawn_local(async move {
            match api::admin_mail_test(&test_to.get_untracked()).await {
                Ok(()) => mail_note.set((false, "The mail server took it. Look for it at that address.".into())),
                Err(why) => mail_note.set((true, why)),
            }
        });
    };
    let mail_on = move || view_of.with(|v| v.as_ref().is_some_and(|v| v.mail.on));
    let field = move |label: &'static str, kind: &'static str, hint: &'static str, value: RwSignal<String>| {
        view! {
            <label>{label}
                <input type=kind placeholder=hint autocomplete="off" prop:value=move || value.get() on:input=move |ev| value.set(event_target_value(&ev))/>
            </label>
        }
    };
    let remove = move |id: String| {
        spawn_local(async move {
            match api::admin_remove_user(&id).await {
                Ok(()) => load(),
                Err(why) => note.set(why),
            }
        });
    };
    view! {
        <div class="dialog-back" on:click=move |_| open.set(false)>
            <div class="dialog wide" on:click=|ev| ev.stop_propagation()>
                <h2>"Players and access"</h2>
                <p class="empty">
                    "Administrators are named in the server's configuration (YARD_ADMINS): "
                    {move || view_of.with(|v| v.as_ref().map(|v| if v.admins.is_empty() { "none".to_string() } else { v.admins.join(", ") }))}
                    ". They see and may change everything."
                </p>
                <h3>"Signing in"</h3>
                {switch("A password or email link only works while the player is in the game", "A link asked for in the game with /shipyard always needs the player there. Off: a password or an email link also works from anywhere.", |s| s.require_online, |s, on| s.require_online = on)}
                <h3>"What players see"</h3>
                {switch("Members of a faction see each other's designs", "Who is in which faction is read from the game as it is now", |s| s.faction_see, |s, on| s.faction_see = on)}
                {switch("...and may change them", "Off: faction mates can look but not edit", |s| s.faction_edit, |s, on| s.faction_edit = on)}
                {switch("Every player sees every player's designs (to look at)", "", |s| s.see_all, |s, on| s.see_all = on)}
                {switch("Every player sees the designs that belong to nobody", "Designs brought in before there were accounts, and game blueprints with no owner", |s| s.unowned_see, |s, on| s.unowned_see = on)}
                {switch("...and may change them", "", |s| s.unowned_edit, |s, on| s.unowned_edit = on)}
                <p class="empty note">{move || view_of.with(|v| v.as_ref().map(|v| format!("{} design(s) belong to nobody right now. A blueprint of the game gets the owner the game's catalog names once the game reports it.", v.unowned)))}</p>
                <h3>"What players may do"</h3>
                {switch("Start new designs and upload blueprints", "", |s| s.create, |s, on| s.create = on)}
                {switch("Make designs from 3D models", "", |s| s.import, |s, on| s.import = on)}
                {switch("Ask the assistant to build", "", |s| s.assistant, |s, on| s.assistant = on)}
                {switch("Delete their own designs", "", |s| s.delete, |s, on| s.delete = on)}
                {switch("Switch the exchange with the game and link designs to shipyards there", "", |s| s.sync, |s, on| s.sync = on)}
                <h3>"Sign-in links by email"</h3>
                <p class="empty note">{move || view_of.with(|v| v.as_ref().map(|v| match (v.mail.on, v.mail.from_config) {
                    (false, _) => "Off: no mail server is set. Players sign in from the game with /shipyard. Fill this in to let them ask for a link by email as well.",
                    (true, true) => "On, with the mail server from the server's configuration. Saving here uses these values in its place.",
                    (true, false) => "On, with the mail server set here.",
                }))}</p>
                <div class="mail-form">
                    {field("Mail server (SMTP host)", "text", "smtp.example.com", host)}
                    {field("Port (587 STARTTLS, 465 TLS)", "text", "587", port)}
                    {field("User name", "text", "empty if the server asks for none", user)}
                    <label>"Password"
                        <input type="password" autocomplete="new-password"
                               placeholder=move || if view_of.with(|v| v.as_ref().is_some_and(|v| v.mail.has_password)) { "set; leave empty to keep it" } else { "" }
                               prop:value=move || pass.get() on:input=move |ev| pass.set(event_target_value(&ev))/>
                    </label>
                    {field("Mail comes from", "text", "Shipyard <shipyard@example.com>", from)}
                    {field("Send a test to", "text", "you@example.com", test_to)}
                </div>
                <div class="row left">
                    <button on:click=move |_| save_mail()>"Save the mail server"</button>
                    <button disabled=move || !mail_on() on:click=move |_| test_mail()>"Send a test"</button>
                    <button disabled=move || !view_of.with(|v| v.as_ref().is_some_and(|v| v.mail.on && !v.mail.from_config)) on:click=move |_| mail_off()>"Turn off"</button>
                </div>
                <p class="note" class:warning=move || mail_note.get().0>{move || mail_note.get().1}</p>
                <h3>"Accounts"</h3>
                <table class="users">
                    <tr><th>"Player"</th><th>"Faction"</th><th>"Email"</th><th>"Designs"</th><th></th></tr>
                    {move || view_of.get().map(|v| v.users.into_iter().map(|u| {
                        let id = u.id.clone();
                        view! {
                            <tr>
                                <td>
                                    <span class="dot-online" class:on=u.online></span>
                                    {u.player.clone().unwrap_or_else(|| "(no player yet)".into())}
                                    {u.admin.then_some(" ★")}
                                </td>
                                <td>{u.faction.clone().unwrap_or_default()}</td>
                                <td>{u.email.clone().unwrap_or_default()}</td>
                                <td>{u.designs}</td>
                                <td><button title="Removes the account and signs it out. The player's designs stay theirs, and they can come back with /shipyard." on:click=move |_| remove(id.clone())>"Remove"</button></td>
                            </tr>
                        }
                    }).collect_view())}
                </table>
                <p class="note">{move || note.get()}</p>
                <div class="row">
                    <button class="current" on:click=move |_| open.set(false)>"Done"</button>
                </div>
            </div>
        </div>
    }
}

/// The walk through getting a shipyard of the game onto this page, with each
/// step ticked as the game reports it done.
#[component]
pub fn GameGuide(ctx: Ctx, open: RwSignal<bool>) -> impl IntoView {
    let yards = RwSignal::new(Vec::<GameYard>::new());
    let look = move || {
        spawn_local(async move {
            if let Ok(list) = api::game_yards().await {
                if yards.with_untracked(|old| *old != list) {
                    yards.set(list);
                }
            }
        });
    };
    look();
    let watch = set_interval_with_handle(look, std::time::Duration::from_secs(4));
    on_cleanup(move || {
        if let Ok(handle) = watch {
            handle.clear();
        }
    });
    let me = move || Account::get().unwrap_or_default();
    let connected = move || ctx.game.get().seconds_ago.is_some_and(|s| s <= 45);
    let seen = move || yards.with(|y| !y.is_empty());
    let holding = move || yards.with(|y| y.iter().any(|y| !y.designs.is_empty() || y.state == YardState::Loaded));
    let linked = move || ctx.yard.with(Option::is_some);
    let tick = |done: bool| if done { "✓" } else { "○" };
    let has_design = move || ctx.current.with(Option::is_some);
    view! {
        <div class="dialog-back" on:click=move |_| open.set(false)>
            <div class="dialog wide" on:click=|ev| ev.stop_propagation()>
                <h2>"Using a shipyard in the game"</h2>
                <p class="empty">"A design here and a design in a shipyard of the game can follow each other: build on either side, and the other keeps up. Each step is ticked once the game reports it."</p>
                <ol class="guide">
                    <li class:done=connected>
                        <span class="tick">{move || tick(connected())}</span>
                        <div>
                            <strong>"The game server talks to this shipyard"</strong>
                            <p class="empty">{move || if connected() { "It does.".to_string() } else { "Nothing has been heard from it lately. The game server needs the Shipyard Helper mod, with its sync address set to this shipyard; ask an administrator.".to_string() }}</p>
                        </div>
                    </li>
                    <Show when=move || me().auth>
                        <li class:done=move || me().online>
                            <span class="tick">{move || tick(me().online)}</span>
                            <div>
                                <strong>"Be in the game"</strong>
                                <p class="empty">{move || if me().online { format!("{} is in the game.", me().player.unwrap_or_default()) } else { format!("Join the game server as {}.", me().player.unwrap_or_default()) }}</p>
                            </div>
                        </li>
                    </Show>
                    <li class:done=seen>
                        <span class="tick">{move || tick(seen())}</span>
                        <div>
                            <strong>"Go to your faction's station, and stay near it"</strong>
                            <p class="empty">"The game only knows a shipyard while its station is loaded, which it is while a player is close by. The station needs a Shipyard Computer with its shipyard frame built and power to run."</p>
                            <Show when=move || me().auth>
                                <p class="empty">{move || match me().faction { Some(f) => format!("You see the shipyards on stations of your faction, {f}."), None => "You are in no faction, so no shipyard is shown to you: join or found one in the game.".to_string() }}</p>
                            </Show>
                            {move || yards.get().into_iter().map(|y| {
                                let state = match y.state {
                                    YardState::Idle => "nothing loaded".to_string(),
                                    YardState::Loaded => y.loaded.as_ref().and_then(|uid| y.designs.iter().find(|d| d.uid == *uid)).map_or("a design loaded".into(), |d| format!("\"{}\" loaded", d.name)),
                                    YardState::Busy => "busy".to_string(),
                                };
                                view! { <div class="guide-yard">{format!("{}: shipyard at {}, {}, {} ({state}, holds {} design(s))", y.station, y.at[0], y.at[1], y.at[2], y.designs.len())}</div> }
                            }).collect_view()}
                        </div>
                    </li>
                    <li class:done=holding>
                        <span class="tick">{move || tick(holding())}</span>
                        <div>
                            <strong>"Put a design in the shipyard"</strong>
                            <p class="empty">"Use the Shipyard Computer (R on it) and give it an order: \"Create new design\" for an empty one, or make one from a blueprint of the catalog, or load a design the shipyard already holds. You can also skip this and let this page make the design: see the next step."</p>
                        </div>
                    </li>
                    <li class:done=linked>
                        <span class="tick">{move || tick(linked())}</span>
                        <div>
                            <strong>"Link a design here to it"</strong>
                            <p class="empty">"Open a design on this page. In the panel on the left, \"Link to a shipyard design...\" lists the shipyards: \"Take the shipyard's\" brings the game's design here, \"Send this one\" puts yours in its place, and \"New design in this shipyard\" makes one there from yours. From then on changes move both ways while the design is loaded in its shipyard."</p>
                            <Show when=move || has_design() && !linked()>
                                <button on:click=move |_| { open.set(false); ctx.pick_yard(true); }>"Show the shipyards for the open design"</button>
                            </Show>
                            <Show when=move || !has_design()>
                                <p class="empty">"No design is open: pick one from the list on the left first."</p>
                            </Show>
                        </div>
                    </li>
                </ol>
                <div class="row">
                    <button class="current" on:click=move |_| open.set(false)>"Close"</button>
                </div>
            </div>
        </div>
    }
}
