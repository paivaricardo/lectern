// SPDX-FileCopyrightText: 2019 Bilal Elmoussaoui
// SPDX-FileCopyrightText: 2024-2026 Alessio Biancalana <alessio@dottorblaster.it>
// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: X11 AND Apache-2.0 AND GPL-3.0-or-later

use relm4::{
    abstractions::Toaster,
    actions::{RelmAction, RelmActionGroup},
    adw::{self, prelude::AdwDialogExt},
    gtk, main_application, Component, ComponentController, ComponentParts, ComponentSender,
    Controller,
};

use gtk::prelude::{
    ApplicationExt, ButtonExt, Cast, EditableExt, GtkApplicationExt, GtkWindowExt, IsA,
    ListModelExt, OrientableExt, SettingsExt, WidgetExt,
};
use gtk::{gio, glib};

use gettextrs::{gettext, pgettext};

use crate::article::{Article, ArticleRenderer, ArticleRendererInput};
use crate::config::{APP_ID, PROFILE};
use crate::modals::about::AboutDialog;
use crate::modals::add_bookmark::{AddBookmarkDialog, AddBookmarkOutput};
use crate::modals::login::{LoginDialog, LoginOutput};
use crate::network::{instapaper, page};
use crate::persistence::articles::{self, PersistedArticle};
use crate::persistence::token::{self, TokenPair};
use anyhow::Context;
use article_scraper::Readability;
use reqwest::Client;
use std::collections::HashSet;
use std::fmt;
use url::Url;

pub(super) struct App {
    loading: bool,
    tokens: Option<TokenPair>,
    username: String,
    article_html: Option<String>,
    article_title: Option<String>,
    article_uri: Option<String>,
    current_article: CurrentArticle,
    toaster: Toaster,
    login_dialog: Option<Controller<LoginDialog>>,
    add_bookmark_dialog: Option<Controller<AddBookmarkDialog>>,
    article_renderer: Controller<ArticleRenderer>,
    search_mode: bool,
    search_query: String,
    all_articles: Vec<Article>,
    visible_articles: Vec<Article>,
    sidebar: adw::Sidebar,
    sidebar_section: adw::SidebarSection,
    selected_item_id: Option<String>,
    selected_tag: Option<String>,
    available_tags: Vec<String>,
    tag_model: gtk::StringList,
}

#[derive(Debug)]
pub(super) enum AppMsg {
    Quit,
    StartLogin,
    LoginCompleted(TokenPair, String),
    LoginCancelled,
    Logout,
    ArticleSelected(String, String, String, String, f64, Vec<String>),
    ArticleActivated(u32),
    RefreshArticles,
    ArchiveArticle,
    CopyArticleUrl,
    OpenArticle,
    /// The browser did not open; `domain` is the `GLib` error domain, the
    /// only part of the error kept (its message may hold the URL).
    OpenArticleFailed {
        domain: String,
    },
    ShowAddBookmarkDialog,
    AddBookmarkCompleted(String, Vec<String>),
    AddBookmarkCancelled,
    ToggleSearchMode,
    UpdateSearchQuery(String),
    ClearSearch,
    SetTagFilter(Option<String>),
}

#[derive(Debug)]
pub(super) enum CommandMsg {
    RefreshedArticles(Vec<Article>),
    /// An article's HTML; `load` says which load it answers, so that a late
    /// answer to an earlier one is dropped.
    ScrapedArticle {
        load: ArticleLoad,
        html: ArticleHtml,
    },
    ArticleFailed {
        load: ArticleLoad,
        /// The article's host, the only part of its URL a log line holds.
        host: String,
        error: anyhow::Error,
    },
    ArticleArchived(String),
    BookmarkAdded,
    Error(String),
}

/// An article's readable HTML. Its `Debug` output is the length only: the
/// text is the user's reading, and messages are `Debug`.
pub(super) struct ArticleHtml(String);

impl fmt::Debug for ArticleHtml {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ArticleHtml({} bytes)", self.0.len())
    }
}

/// One load of an article's text, counted from the start of the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ArticleLoad(u64);

/// The open article and its latest load. Selecting an article starts a new
/// load, even when it is the article already open, so that the answer to an
/// earlier load (a late failure of A after A → B → A, say) never takes the
/// place of the latest one.
#[derive(Debug, Default)]
struct CurrentArticle {
    item_id: Option<String>,
    loads: u64,
}

impl CurrentArticle {
    /// Opens the article `item_id` and starts a load of it.
    fn select(&mut self, item_id: String) -> ArticleLoad {
        self.item_id = Some(item_id);
        self.loads += 1;
        ArticleLoad(self.loads)
    }

    /// Closes the open article; no load answered after this counts.
    fn clear(&mut self) {
        self.item_id = None;
        self.loads += 1;
    }

    /// Closes the open article if it is `item_id`, and says whether it was.
    fn close_if(&mut self, item_id: &str) -> bool {
        let open = self.item_id() == Some(item_id);
        if open {
            self.clear();
        }
        open
    }

    fn item_id(&self) -> Option<&str> {
        self.item_id.as_deref()
    }

    /// Whether `load` is the latest load of the open article.
    fn is_latest(&self, load: ArticleLoad) -> bool {
        self.item_id.is_some() && load == ArticleLoad(self.loads)
    }
}

relm4::new_action_group!(pub(super) WindowActionGroup, "win");
relm4::new_stateless_action!(PreferencesAction, WindowActionGroup, "preferences");
relm4::new_stateless_action!(pub(super) ShortcutsAction, WindowActionGroup, "show-help-overlay");
relm4::new_stateless_action!(AboutAction, WindowActionGroup, "about");
relm4::new_stateless_action!(LogoutAction, WindowActionGroup, "logout");

#[relm4::component(pub)]
impl Component for App {
    type Init = ();
    type Input = AppMsg;
    type Output = ();
    type CommandOutput = CommandMsg;
    type Widgets = AppWidgets;

    menu! {
        primary_menu: {
            section! {
                &gettext("_Preferences") => PreferencesAction,
                &gettext("_Keyboard") => ShortcutsAction,
                &gettext("_About Lectern") => AboutAction,
                &gettext("_Logout") => LogoutAction,
            }
        }
    }

    view! {
        main_window = adw::ApplicationWindow::new(&main_application()) {
            set_visible: true,
            #[watch]
            set_title: Some(&window_title(
                model.article_title.as_deref(),
                model.article_uri.as_deref(),
            )),

            connect_close_request[sender] => move |_| {
                sender.input(AppMsg::Quit);
                glib::Propagation::Stop
            },

            add_css_class?: if PROFILE == "Devel" {
                    Some("devel")
                } else {
                    None
                },
            adw::NavigationSplitView {
                #[wrap(Some)]
                set_sidebar = &adw::NavigationPage {
                    adw::ToolbarView {
                        set_top_bar_style: adw::ToolbarStyle::Raised,

                        add_top_bar = if model.search_mode {
                            &adw::HeaderBar {
                                #[wrap(Some)]
                                set_title_widget = &gtk::SearchEntry {
                                    set_placeholder_text: Some(&gettext("Search articles...")),
                                    connect_search_changed[sender] => move |entry| {
                                        sender.input(AppMsg::UpdateSearchQuery(entry.text().to_string()));
                                    },
                                    grab_focus: (),
                                },

                                pack_end = &gtk::Button {
                                    set_icon_name: "window-close-symbolic",
                                    set_tooltip_text: Some(&gettext("Close search")),
                                    connect_clicked => AppMsg::ClearSearch,
                                },
                            }
                        } else {
                            &adw::HeaderBar {
                                pack_start = if model.loading {
                                    &adw::Spinner {
                                        set_halign: gtk::Align::Center,
                                        set_valign: gtk::Align::Center,
                                    }
                                } else {
                                    &gtk::Button {
                                        set_icon_name: "view-refresh-symbolic",
                                        connect_clicked => AppMsg::RefreshArticles
                                    }
                                },

                                #[wrap(Some)]
                                set_title_widget = &gtk::DropDown::new(Some(model.tag_model.clone()), gtk::Expression::NONE) {
                                    #[watch]
                                    set_visible: model.tokens.is_some() && !model.available_tags.is_empty(),
                                    connect_selected_notify[sender] => move |dropdown| {
                                        let selected = dropdown.selected();
                                        if selected == 0 || selected == gtk::INVALID_LIST_POSITION {
                                            sender.input(AppMsg::SetTagFilter(None));
                                        } else if let Some(item) = dropdown.model()
                                            .and_then(|m| m.item(selected))
                                            .and_then(|obj| obj.downcast::<gtk::StringObject>().ok())
                                        {
                                            sender.input(AppMsg::SetTagFilter(Some(item.string().to_string())));
                                        }
                                    },
                                },

                                pack_end = &gtk::Box {
                                    gtk::Button {
                                        #[watch]
                                        set_visible: model.tokens.is_some(),
                                        set_icon_name: "system-search-symbolic",
                                        set_tooltip_text: Some(&gettext("Search articles")),
                                        connect_clicked => AppMsg::ToggleSearchMode,
                                    },

                                    gtk::Button {
                                        #[watch]
                                        set_visible: model.tokens.is_some(),
                                        set_icon_name: "list-add-symbolic",
                                        set_tooltip_text: Some(&gettext("Add bookmark")),
                                        connect_clicked => AppMsg::ShowAddBookmarkDialog,
                                    },

                                    gtk::MenuButton {
                                        set_icon_name: "open-menu-symbolic",
                                        set_menu_model: Some(&primary_menu),
                                    },
                                },
                            }
                        },

                        #[wrap(Some)]
                        set_content = &gtk::Box {
                            set_orientation: gtk::Orientation::Vertical,

                            gtk::Button::with_label(&gettext("Login")) {
                                #[watch]
                                set_visible: model.tokens.is_none(),
                                connect_clicked => AppMsg::StartLogin,
                            },

                            #[local_ref]
                            sidebar_widget -> adw::Sidebar {
                                set_vexpand: true,

                                #[watch]
                                set_visible: model.tokens.is_some(),
                            }
                        }
                    },
                },

                adw::NavigationPage {
                    #[local_ref]
                    toast_overlay -> adw::ToastOverlay {
                        set_vexpand: true,

                        adw::ToolbarView {
                          set_top_bar_style: adw::ToolbarStyle::Raised,

                          add_top_bar = &adw::HeaderBar {
                                #[name = "back_button"]
                                pack_start = &gtk::Box{
                                    gtk::Button {
                                        set_icon_name: "box-symbolic",
                                        connect_clicked => AppMsg::ArchiveArticle
                                    },
                                    gtk::Button {
                                        set_icon_name: "edit-copy-symbolic",
                                        connect_clicked => AppMsg::CopyArticleUrl
                                    },
                                    gtk::Button {
                                        set_icon_name: "adw-external-link-symbolic",
                                        connect_clicked => AppMsg::OpenArticle
                                    },
                                },

                                // AdwWindowTitle ellipsizes its title, so a
                                // long one never widens the window.
                                #[wrap(Some)]
                                set_title_widget = &adw::WindowTitle {
                                    #[watch]
                                    set_title: &header_title(
                                        model.article_title.as_deref(),
                                        model.article_uri.as_deref(),
                                    ),
                                }
                            },

                            #[wrap(Some)]
                            set_content = &gtk::Box {
                                set_hexpand: true,
                                 gtk::Label {
                                    #[watch]
                                    set_visible: model.article_html.is_none(),
                                    add_css_class: "title-1",
                                    set_hexpand: true,
                                    set_text: &gettext("Select an article"),
                                },
                                #[local_ref]
                                article_renderer_widget -> gtk::ScrolledWindow {
                                    #[watch]
                                    set_visible: model.article_html.is_some(),
                                },
                            }
                        },
                    },
                },
            },
        }
    }

    fn init(
        _init: Self::Init,
        root: Self::Root,
        sender: ComponentSender<Self>,
    ) -> ComponentParts<Self> {
        let tokens = token::read_tokens().ok();

        let username = String::new();

        let sidebar_section = adw::SidebarSection::new();
        let sidebar = adw::Sidebar::new();
        sidebar.append(sidebar_section.clone());

        let sidebar_sender = sender.clone();
        sidebar.connect_activated(move |_, position| {
            sidebar_sender.input(AppMsg::ArticleActivated(position));
        });

        let cached_articles = articles::read_articles().unwrap_or_default();

        let all_articles: Vec<Article> = cached_articles
            .iter()
            .map(|article| Article {
                title: article.title.clone(),
                uri: article.uri.clone(),
                item_id: article.item_id.clone(),
                description: article.description.clone(),
                time: article.time,
                tags: article.tags.clone(),
            })
            .collect();

        let article_renderer = ArticleRenderer::builder().launch(()).detach();

        let mut available_tags: Vec<String> = all_articles
            .iter()
            .flat_map(|a| a.tags.iter().cloned())
            .collect::<HashSet<String>>()
            .into_iter()
            .collect();
        available_tags.sort();

        let all_label = gettext("All");
        let mut tag_items: Vec<&str> = vec![&all_label];
        tag_items.extend(available_tags.iter().map(String::as_str));
        let tag_model = gtk::StringList::new(&tag_items);

        let mut model = Self {
            tokens,
            username,
            sidebar,
            sidebar_section,
            visible_articles: Vec::new(),
            selected_item_id: None,
            article_html: None,
            article_title: None,
            article_uri: None,
            current_article: CurrentArticle::default(),
            loading: false,
            toaster: Toaster::default(),
            login_dialog: None,
            add_bookmark_dialog: None,
            article_renderer,
            search_mode: false,
            search_query: String::new(),
            all_articles,
            selected_tag: None,
            available_tags,
            tag_model,
        };

        model.rebuild_article_list();

        let toast_overlay = model.toaster.overlay_widget();

        let sidebar_widget = model.sidebar.clone();

        let article_renderer_widget = model.article_renderer.widget();

        let widgets = view_output!();

        let mut actions = RelmActionGroup::<WindowActionGroup>::new();

        let shortcuts_action = {
            let main_window = widgets.main_window.clone();
            RelmAction::<ShortcutsAction>::new_stateless(move |_| {
                build_shortcuts_dialog().present(Some(&main_window));
            })
        };

        let about_action = {
            RelmAction::<AboutAction>::new_stateless(move |_| {
                AboutDialog::builder().launch(()).detach();
            })
        };

        let logout_action = {
            let sender_clone = sender.clone();
            RelmAction::<LogoutAction>::new_stateless(move |_| {
                sender_clone.input(AppMsg::Logout);
            })
        };

        actions.add_action(shortcuts_action);
        actions.add_action(about_action);
        actions.add_action(logout_action);
        actions.register_for_widget(&widgets.main_window);

        main_application().set_accels_for_action("win.show-help-overlay", &["<Control>question"]);

        widgets.load_window_size();

        ComponentParts { model, widgets }
    }

    // One arm per message, as relm4 writes it. The longest arms (login,
    // logout and the Instapaper calls) change in Stage 3, when the token
    // moves to the keyring and the core replaces the v1 client.
    #[expect(
        clippy::too_many_lines,
        reason = "one arm per message; the longest ones change in Stage 3"
    )]
    fn update(&mut self, message: Self::Input, sender: ComponentSender<Self>, root: &Self::Root) {
        match message {
            AppMsg::Quit => main_application().quit(),
            AppMsg::ArticleActivated(position) => {
                if let Some(article) = self.visible_articles.get(position as usize) {
                    self.selected_item_id = Some(article.item_id.clone());
                    sender.input(AppMsg::ArticleSelected(
                        article.title.clone(),
                        article.uri.clone(),
                        article.item_id.clone(),
                        article.description.clone(),
                        article.time,
                        article.tags.clone(),
                    ));
                }
            }
            AppMsg::ArticleSelected(title, uri, item_id, description, time, tags) => {
                self.article_title = Some(title.clone());
                self.article_uri = Some(uri.clone());
                let load = self.current_article.select(item_id);

                self.article_renderer
                    .emit(ArticleRendererInput::SetTitle(title));

                self.article_renderer
                    .emit(ArticleRendererInput::SetMetadata {
                        url: uri.clone(),
                        description: description.clone(),
                        time,
                        tags,
                    });

                sender.oneshot_command(async move {
                    let fetched = match page::client() {
                        Ok(client) => fetch_article(&client, &uri).await,
                        Err(error) => {
                            Err(anyhow::Error::new(error).context("could not download the article"))
                        }
                    };
                    match fetched {
                        Ok(html) => CommandMsg::ScrapedArticle {
                            load,
                            html: ArticleHtml(html),
                        },
                        Err(error) => CommandMsg::ArticleFailed {
                            load,
                            host: ArticleRenderer::log_host(&uri),
                            error,
                        },
                    }
                });
            }
            AppMsg::StartLogin => {
                let login_dialog =
                    LoginDialog::builder()
                        .launch(())
                        .forward(sender.input_sender(), |output| match output {
                            LoginOutput::LoggedIn(tokens, username) => {
                                AppMsg::LoginCompleted(tokens, username)
                            }
                            LoginOutput::Cancelled => AppMsg::LoginCancelled,
                        });

                self.login_dialog = Some(login_dialog);
            }
            AppMsg::LoginCompleted(tokens, username) => {
                if let Err(error) = token::save_tokens(&tokens) {
                    tracing::warn!(error = %format!("{error:#}"), "could not save the login");
                    self.show_toast(&gettext("Failed to save login"), ERROR_TOAST_SECONDS);
                }
                self.tokens = Some(tokens);
                self.username = username;
                self.login_dialog = None;
                sender.input(AppMsg::RefreshArticles);
            }
            AppMsg::LoginCancelled => {
                self.login_dialog = None;
            }
            AppMsg::Logout => {
                if let Err(error) = token::clear_tokens() {
                    tracing::warn!(
                        error = %format!("{error:#}"),
                        "could not remove the saved login"
                    );
                    self.show_toast(
                        &gettext("Failed to remove saved login"),
                        ERROR_TOAST_SECONDS,
                    );
                }
                if let Err(error) = articles::clear_articles() {
                    tracing::warn!(
                        error = %format!("{error:#}"),
                        "could not clear the articles cache"
                    );
                    self.show_toast(
                        &gettext("Failed to remove cached articles"),
                        ERROR_TOAST_SECONDS,
                    );
                }
                self.tokens = None;
                self.username = String::new();
                self.sidebar_section.remove_all();
                self.visible_articles.clear();
                self.selected_item_id = None;
                self.sidebar.set_selected(gtk::INVALID_LIST_POSITION);
                self.article_html = None;
                self.article_title = None;
                self.article_uri = None;
                self.current_article.clear();
                self.all_articles.clear();
                self.search_query.clear();
                self.search_mode = false;
                self.selected_tag = None;
                self.available_tags.clear();
                self.tag_model
                    .splice(0, self.tag_model.n_items(), &[&gettext("All")]);
            }
            AppMsg::RefreshArticles => {
                if let Some(tokens) = self.tokens.clone() {
                    self.loading = true;

                    sender.oneshot_command(async move {
                        let client = instapaper::client();
                        let entries = instapaper::get_bookmarks(&client, &tokens).await;

                        match entries {
                            Ok(bookmarks) => {
                                let parsed_entries =
                                    crate::article::parse_instapaper_response(bookmarks);
                                CommandMsg::RefreshedArticles(parsed_entries)
                            }
                            Err(e) => {
                                tracing::warn!(error = %e, "could not refresh the articles");
                                CommandMsg::Error(format!(
                                    "{}: {}",
                                    gettext("Failed to refresh articles"),
                                    e
                                ))
                            }
                        }
                    });
                }
            }
            AppMsg::ArchiveArticle => {
                if let (Some(tokens), Some(item_id)) = (
                    self.tokens.clone(),
                    self.current_article.item_id().map(str::to_owned),
                ) {
                    sender.oneshot_command(async move {
                        let client = instapaper::client();
                        let bookmark_id: i64 = item_id.parse().unwrap_or(0);
                        match instapaper::archive_bookmark(&client, &tokens, bookmark_id).await {
                            Ok(()) => CommandMsg::ArticleArchived(item_id),
                            Err(e) => {
                                tracing::warn!(error = %e, "could not archive the article");
                                CommandMsg::Error(format!(
                                    "{}: {}",
                                    gettext("Failed to archive article"),
                                    e
                                ))
                            }
                        }
                    });
                }
            }
            AppMsg::CopyArticleUrl => {
                if let Some(uri) = &self.article_uri {
                    crate::persistence::clipboard::copy(root, uri);
                    self.show_toast(&gettext("URL copied to clipboard"), TOAST_SECONDS);
                }
            }
            AppMsg::OpenArticle => {
                if let Some(uri) = &self.article_uri {
                    match check_web_address(uri) {
                        Ok(()) => {
                            // Inside the Flatpak sandbox this goes through the
                            // OpenURI portal.
                            let sender = sender.clone();
                            gtk::UriLauncher::new(uri).launch(
                                Some(root),
                                gio::Cancellable::NONE,
                                move |result| {
                                    if let Some(domain) =
                                        result.err().as_ref().and_then(launch_failure)
                                    {
                                        sender.input(AppMsg::OpenArticleFailed { domain });
                                    }
                                },
                            );
                        }
                        Err(scheme) => {
                            tracing::warn!(%scheme, "the article address is not a web address");
                            self.show_toast(
                                &gettext("Failed to open article in browser"),
                                ERROR_TOAST_SECONDS,
                            );
                        }
                    }
                }
            }
            AppMsg::OpenArticleFailed { domain } => {
                tracing::warn!(%domain, "could not open the article in the browser");
                self.show_toast(
                    &gettext("Failed to open article in browser"),
                    ERROR_TOAST_SECONDS,
                );
            }
            AppMsg::ShowAddBookmarkDialog => {
                if let Some(tokens) = self.tokens.clone() {
                    let add_bookmark_dialog = AddBookmarkDialog::builder().launch(tokens).forward(
                        sender.input_sender(),
                        |output| match output {
                            AddBookmarkOutput::BookmarkAdded(url, tags) => {
                                AppMsg::AddBookmarkCompleted(url, tags)
                            }
                            AddBookmarkOutput::Cancelled => AppMsg::AddBookmarkCancelled,
                        },
                    );
                    self.add_bookmark_dialog = Some(add_bookmark_dialog);
                }
            }
            AppMsg::AddBookmarkCompleted(url, tags) => {
                if let Some(tokens) = self.tokens.clone() {
                    sender.oneshot_command(async move {
                        let client = instapaper::client();
                        match instapaper::add_bookmark(&client, &tokens, &url, &tags).await {
                            Ok(_) => CommandMsg::BookmarkAdded,
                            Err(e) => {
                                tracing::warn!(error = %e, "could not add the bookmark");
                                CommandMsg::Error(format!(
                                    "{}: {}",
                                    gettext("Failed to add bookmark"),
                                    e
                                ))
                            }
                        }
                    });
                }
                self.add_bookmark_dialog = None;
            }
            AppMsg::AddBookmarkCancelled => {
                self.add_bookmark_dialog = None;
            }
            AppMsg::ToggleSearchMode => {
                self.search_mode = !self.search_mode;
                if !self.search_mode {
                    self.search_query.clear();
                    self.rebuild_article_list();
                }
            }
            AppMsg::UpdateSearchQuery(query) => {
                self.search_query = query;
                self.rebuild_article_list();
            }
            AppMsg::ClearSearch => {
                self.search_mode = false;
                self.search_query.clear();
                self.rebuild_article_list();
            }
            AppMsg::SetTagFilter(tag) => {
                self.selected_tag = tag;
                self.rebuild_article_list();
            }
        }
    }

    fn update_cmd(
        &mut self,
        message: Self::CommandOutput,
        sender: ComponentSender<Self>,
        _: &Self::Root,
    ) {
        match message {
            CommandMsg::RefreshedArticles(entries) => {
                self.loading = false;

                self.all_articles.clone_from(&entries);

                let mut tags: Vec<String> = entries
                    .iter()
                    .flat_map(|a| a.tags.iter().cloned())
                    .collect::<HashSet<String>>()
                    .into_iter()
                    .collect();
                tags.sort();
                self.available_tags = tags;
                // Counts only: titles and tag names are the user's reading list.
                tracing::debug!(
                    articles = entries.len(),
                    tagged = entries.iter().filter(|a| !a.tags.is_empty()).count(),
                    tags = self.available_tags.len(),
                    "refreshed the articles"
                );

                let all_label = gettext("All");
                let mut tag_items: Vec<&str> = vec![&all_label];
                tag_items.extend(self.available_tags.iter().map(String::as_str));
                self.tag_model
                    .splice(0, self.tag_model.n_items(), &tag_items);

                self.rebuild_article_list();

                let persisted: Vec<PersistedArticle> = entries
                    .iter()
                    .map(|a| PersistedArticle {
                        title: a.title.clone(),
                        uri: a.uri.clone(),
                        item_id: a.item_id.clone(),
                        description: a.description.clone(),
                        time: a.time,
                        tags: a.tags.clone(),
                    })
                    .collect();

                if let Err(e) = articles::save_articles(&persisted) {
                    tracing::warn!(error = %e, "could not save the articles cache");
                }
            }
            CommandMsg::ScrapedArticle {
                load,
                html: ArticleHtml(html),
            } => {
                if self.current_article.is_latest(load) {
                    self.article_html = Some(html.clone());
                    self.article_renderer
                        .emit(ArticleRendererInput::SetContent(html));
                } else {
                    tracing::debug!("dropped an article that is no longer open");
                }
            }
            CommandMsg::ArticleFailed { load, host, error } => {
                tracing::warn!(
                    %host,
                    error = %format!("{error:#}"),
                    "could not load the article"
                );
                if self.current_article.is_latest(load) {
                    // Not the previous article's text under this one's title.
                    self.article_html = None;
                    self.show_toast(&gettext("Failed to load article"), ERROR_TOAST_SECONDS);
                }
            }
            CommandMsg::ArticleArchived(item_id) => {
                self.all_articles.retain(|a| a.item_id != item_id);

                // Another article may have opened while the archive ran.
                if self.current_article.close_if(&item_id) {
                    self.article_html = None;
                    self.article_title = None;
                    self.article_uri = None;
                }
                sender.input(AppMsg::RefreshArticles);
            }
            CommandMsg::BookmarkAdded => {
                self.show_toast(&gettext("Bookmark added successfully"), TOAST_SECONDS);
                sender.input(AppMsg::RefreshArticles);
            }
            CommandMsg::Error(error) => {
                self.loading = false;
                self.show_toast(&error, ERROR_TOAST_SECONDS);
            }
        }
    }

    fn shutdown(&mut self, widgets: &mut Self::Widgets, _output: relm4::Sender<Self::Output>) {
        let current_articles: Vec<PersistedArticle> = self
            .all_articles
            .iter()
            .map(|a| PersistedArticle {
                title: a.title.clone(),
                uri: a.uri.clone(),
                item_id: a.item_id.clone(),
                description: a.description.clone(),
                time: a.time,
                tags: a.tags.clone(),
            })
            .collect();
        if let Err(error) = articles::save_articles(&current_articles) {
            tracing::warn!(error = %format!("{error:#}"), "could not save the articles cache");
        }

        if let Err(error) = widgets.save_window_size() {
            tracing::warn!(%error, "could not save the window size");
        }
    }
}

/// How long a toast stays, in seconds.
const TOAST_SECONDS: u32 = 3;
/// How long a toast about a failure stays, in seconds.
const ERROR_TOAST_SECONDS: u32 = 5;

impl App {
    /// Shows `title` in a toast, as plain text.
    fn show_toast(&self, title: &str, seconds: u32) {
        let toast = adw::Toast::builder()
            .title(title)
            .use_markup(false)
            .timeout(seconds)
            .build();
        self.toaster.add_toast(toast);
    }

    fn filter_articles(&self) -> Vec<Article> {
        self.all_articles
            .iter()
            .filter(|a| {
                if let Some(ref tag) = self.selected_tag {
                    if !a.tags.contains(tag) {
                        return false;
                    }
                }
                if !self.search_query.is_empty() {
                    let query_lower = self.search_query.to_lowercase();
                    if !a.title.to_lowercase().contains(&query_lower) {
                        return false;
                    }
                }
                true
            })
            .cloned()
            .collect()
    }

    fn rebuild_article_list(&mut self) {
        let filtered = self.filter_articles();

        // AdwSidebar drops its selection when items are removed and
        // auto-selects the first item when items are first added, so restore
        // it explicitly after a rebuild to keep the selection stable across
        // filter changes.
        let restore_pos = self
            .selected_item_id
            .as_ref()
            .and_then(|id| filtered.iter().position(|a| &a.item_id == id));

        self.visible_articles = filtered;

        let section = &self.sidebar_section;
        section.remove_all();
        for article in &self.visible_articles {
            section.append(article.to_sidebar_item());
        }

        let selected = restore_pos
            .and_then(|pos| u32::try_from(pos).ok())
            .unwrap_or(gtk::INVALID_LIST_POSITION);
        self.sidebar.set_selected(selected);

        hide_sidebar_item_chrome(&self.sidebar);
    }
}

/// `AdwSidebar` renders every item as `[icon][title box][suffix]` in a
/// horizontal box, with the built-in title box set to expand.
///
/// Lectern draws the whole article card through the item's `suffix`, so hide
/// the built-in icon/title box to keep the card left-aligned and let it use the
/// full row width.
fn hide_sidebar_item_chrome(widget: &impl IsA<gtk::Widget>) {
    let widget = widget.upcast_ref::<gtk::Widget>();

    let mut child = widget.first_child();
    while let Some(current) = child {
        if let Ok(row) = current.clone().downcast::<gtk::ListBoxRow>() {
            if let Some(row_child) = gtk::prelude::ListBoxRowExt::child(&row) {
                let mut part = row_child.first_child();
                while let Some(part_widget) = part {
                    if !part_widget.has_css_class("article-card") {
                        part_widget.set_visible(false);
                    }
                    part = part_widget.next_sibling();
                }
            }
        }

        hide_sidebar_item_chrome(&current);
        child = current.next_sibling();
    }
}

impl AppWidgets {
    fn save_window_size(&self) -> Result<(), glib::BoolError> {
        let settings = gio::Settings::new(APP_ID);
        let (width, height) = self.main_window.default_size();

        settings.set_int("window-width", width)?;
        settings.set_int("window-height", height)?;

        settings.set_boolean("is-maximized", self.main_window.is_maximized())?;

        Ok(())
    }

    fn load_window_size(&self) {
        let settings = gio::Settings::new(APP_ID);

        let width = settings.int("window-width");
        let height = settings.int("window-height");
        let is_maximized = settings.boolean("is-maximized");

        self.main_window.set_default_size(width, height);

        if is_maximized {
            self.main_window.maximize();
        }
    }
}

fn build_shortcuts_dialog() -> adw::ShortcutsDialog {
    let dialog = adw::ShortcutsDialog::new();

    let general = adw::ShortcutsSection::new(Some(&pgettext("shortcut window", "General")));
    general.add(adw::ShortcutsItem::from_action(
        &pgettext("shortcut window", "Show Shortcuts"),
        "win.show-help-overlay",
    ));
    general.add(adw::ShortcutsItem::from_action(
        &pgettext("shortcut window", "Quit"),
        "app.quit",
    ));
    dialog.add(general);

    dialog
}

/// The open article's title as the titles show it, trimmed, or `None` when
/// no article is open or its title is blank or only an address: the
/// article's own, or any web address. An untitled Instapaper bookmark takes
/// its URL as its title, and no title shows a URL (the shell, the window
/// switcher, screen sharing and accessibility tools read the window's).
fn shown_title<'a>(article_title: Option<&'a str>, article_uri: Option<&str>) -> Option<&'a str> {
    let is_address = |title: &str| {
        article_uri.is_some_and(|uri| uri.trim() == title) || check_web_address(title).is_ok()
    };
    article_title
        .map(str::trim)
        .filter(|title| !title.is_empty() && !is_address(title))
}

/// The window's title: the open article's title and the app's name, or the
/// app's name alone (see [`shown_title`]).
fn window_title(article_title: Option<&str>, article_uri: Option<&str>) -> String {
    match shown_title(article_title, article_uri) {
        // Translators: the window title while an article is open; {} is the
        // article's title.
        Some(title) => gettext("{} — Lectern").replacen("{}", title, 1),
        None => gettext("Lectern"),
    }
}

/// The content header's title: the open article's title, or the app's name
/// (see [`shown_title`]).
fn header_title(article_title: Option<&str>, article_uri: Option<&str>) -> String {
    match shown_title(article_title, article_uri) {
        Some(title) => title.to_owned(),
        None => gettext("Lectern"),
    }
}

/// Checks that `uri` is a web address (`http` or `https`) before the browser
/// gets it: Instapaper keeps whatever address was saved. The error is the
/// scheme, or "none" when `uri` does not parse, the only part of it a log
/// line holds.
fn check_web_address(uri: &str) -> Result<(), String> {
    match Url::parse(uri) {
        Ok(url) if matches!(url.scheme(), "http" | "https") => Ok(()),
        // Name only well-known schemes: what precedes the colon of an address
        // saved without a scheme could be anything, a user name included.
        Ok(url) => Err(match url.scheme() {
            known @ ("file" | "javascript" | "data" | "ftp" | "mailto") => known.to_string(),
            _ => "other".to_string(),
        }),
        Err(_) => Err("none".to_string()),
    }
}

/// What to report of a failed launch of the browser: its error domain, or
/// `None` when the user dismissed or cancelled it themselves. The message is
/// left out, since it may hold the URL.
fn launch_failure(error: &glib::Error) -> Option<String> {
    let by_the_user = error.matches(gtk::DialogError::Dismissed)
        || error.matches(gtk::DialogError::Cancelled)
        || error.matches(gio::IOErrorEnum::Cancelled);
    (!by_the_user).then(|| error.domain().as_str().to_string())
}

/// Downloads the article at `url` with `client` (see [`page::client`]) and
/// extracts its readable HTML.
///
/// The errors say which step failed, and why; none of them holds the URL.
async fn fetch_article(client: &Client, url: &str) -> anyhow::Result<String> {
    let url = Url::parse(url).context("the article URL does not parse")?;
    let page = page::download(client, &url, page::MAX_PAGE_BYTES)
        .await
        .context("could not download the article")?;
    Readability::extract(&page, None).context("could not extract the article")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::widget_inspection;

    fn make_article(title: &str, id: &str, tags: Vec<String>) -> Article {
        Article {
            title: title.to_string(),
            uri: format!("https://example.com/{id}"),
            item_id: id.to_string(),
            description: format!("About {title}"),
            time: 0.0,
            tags,
        }
    }

    #[gtk::test]
    fn test_hide_sidebar_item_chrome_leaves_only_the_card() {
        let section = adw::SidebarSection::new();
        let sidebar = adw::Sidebar::new();
        sidebar.append(section.clone());
        section.append(make_article("A title", "1", vec![]).to_sidebar_item());

        hide_sidebar_item_chrome(&sidebar);

        let list_box: gtk::ListBox =
            widget_inspection::find_descendant_by_type(&sidebar).expect("sidebar list box");

        let mut checked_row = false;
        let mut child = list_box.first_child();
        while let Some(current) = child {
            if let Ok(row) = current.clone().downcast::<gtk::ListBoxRow>() {
                let row_box = gtk::prelude::ListBoxRowExt::child(&row)
                    .and_then(|w| w.downcast::<gtk::Box>().ok())
                    .expect("row content box");

                let mut part = row_box.first_child();
                while let Some(part_widget) = part {
                    assert_eq!(
                        part_widget.has_css_class("article-card"),
                        part_widget.is_visible(),
                        "only the article card should stay visible in the row"
                    );
                    part = part_widget.next_sibling();
                }
                checked_row = true;
            }
            child = current.next_sibling();
        }

        assert!(checked_row, "expected a sidebar row");
    }

    fn filter_by(all_articles: &[Article], query: &str, tag: Option<&str>) -> Vec<Article> {
        all_articles
            .iter()
            .filter(|a| {
                if let Some(tag) = tag {
                    if !a.tags.contains(&tag.to_string()) {
                        return false;
                    }
                }
                if !query.is_empty() {
                    let query_lower = query.to_lowercase();
                    if !a.title.to_lowercase().contains(&query_lower) {
                        return false;
                    }
                }
                true
            })
            .cloned()
            .collect()
    }

    #[test]
    fn test_filter_articles_logic() {
        let all_articles = vec![
            make_article("Rust Programming Language", "1", vec![]),
            make_article("Python Tutorial", "2", vec![]),
            make_article("Advanced Rust Patterns", "3", vec![]),
        ];

        let filtered = filter_by(&all_articles, "rust", None);
        assert_eq!(filtered.len(), 2);
        assert_eq!(filtered[0].title, "Rust Programming Language");
        assert_eq!(filtered[1].title, "Advanced Rust Patterns");

        let filtered_upper = filter_by(&all_articles, "RUST", None);
        assert_eq!(filtered_upper.len(), 2);

        let filtered_none = filter_by(&all_articles, "javascript", None);
        assert_eq!(filtered_none.len(), 0);

        let filtered_empty = filter_by(&all_articles, "", None);
        assert_eq!(filtered_empty.len(), 3);

        let filtered_partial = filter_by(&all_articles, "python", None);
        assert_eq!(filtered_partial.len(), 1);
        assert_eq!(filtered_partial[0].title, "Python Tutorial");
    }

    #[test]
    fn test_filter_articles_by_tag() {
        let all_articles = vec![
            make_article(
                "Rust Book",
                "1",
                vec!["rust".to_string(), "programming".to_string()],
            ),
            make_article("Python Guide", "2", vec!["python".to_string()]),
            make_article("Rust Patterns", "3", vec!["rust".to_string()]),
            make_article("No Tags", "4", vec![]),
        ];

        let filtered = filter_by(&all_articles, "", Some("rust"));
        assert_eq!(filtered.len(), 2);
        assert_eq!(filtered[0].title, "Rust Book");
        assert_eq!(filtered[1].title, "Rust Patterns");

        let filtered_python = filter_by(&all_articles, "", Some("python"));
        assert_eq!(filtered_python.len(), 1);
        assert_eq!(filtered_python[0].title, "Python Guide");

        let filtered_none = filter_by(&all_articles, "", Some("nonexistent"));
        assert_eq!(filtered_none.len(), 0);

        let filtered_all = filter_by(&all_articles, "", None);
        assert_eq!(filtered_all.len(), 4);
    }

    #[test]
    fn test_filter_articles_by_tag_and_search() {
        let all_articles = vec![
            make_article(
                "Rust Book",
                "1",
                vec!["rust".to_string(), "programming".to_string()],
            ),
            make_article("Rust Patterns", "2", vec!["rust".to_string()]),
            make_article("Python Guide", "3", vec!["programming".to_string()]),
        ];

        let filtered = filter_by(&all_articles, "rust", Some("rust"));
        assert_eq!(filtered.len(), 2);

        let filtered2 = filter_by(&all_articles, "book", Some("rust"));
        assert_eq!(filtered2.len(), 1);
        assert_eq!(filtered2[0].title, "Rust Book");

        let filtered3 = filter_by(&all_articles, "guide", Some("rust"));
        assert_eq!(filtered3.len(), 0);
    }

    #[test]
    fn test_collect_available_tags() {
        let articles = [
            make_article(
                "A",
                "1",
                vec!["rust".to_string(), "programming".to_string()],
            ),
            make_article(
                "B",
                "2",
                vec!["python".to_string(), "programming".to_string()],
            ),
            make_article("C", "3", vec![]),
        ];

        let mut tags: Vec<String> = articles
            .iter()
            .flat_map(|a| a.tags.iter().cloned())
            .collect::<HashSet<String>>()
            .into_iter()
            .collect();
        tags.sort();

        assert_eq!(tags, vec!["programming", "python", "rust"]);
    }

    /// A page with enough text for Readability to call it an article.
    const ARTICLE_PAGE: &str = r"<!DOCTYPE html>
<html><head><title>A test article</title></head>
<body><article>
<h1>A test article</h1>
<p>The first paragraph of the test article talks about reading, at some
length, so that the extraction keeps it: readers like long paragraphs with
commas, and so, it seems, does Readability, which scores text by its length,
its commas and the elements around it.</p>
<p>The second paragraph goes on in the same way, with more words, more
commas, and more sentences, because a page with too little text is not an
article, and the extraction would rather give up than return a menu, a footer
or a list of links.</p>
<p>The third paragraph closes the article, again with plenty of words, a few
commas, and nothing else of interest, apart from being part of a test that
needs real-looking content to pass.</p>
</article></body></html>";

    /// A client like [`page::client`], of the test's own: a connection lives
    /// on the runtime that opened it, and each test has a runtime.
    fn test_client() -> Client {
        page::builder().build().unwrap()
    }

    #[tokio::test]
    async fn test_fetch_article_extracts_the_readable_html() {
        let mut server = mockito::Server::new_async().await;
        let mock = server
            .mock("GET", "/article")
            .match_header(
                "user-agent",
                mockito::Matcher::Regex("^Lectern/".to_string()),
            )
            .with_status(200)
            .with_header("content-type", "text/html; charset=utf-8")
            .with_body(ARTICLE_PAGE)
            .create_async()
            .await;

        let url = format!("{}/article", server.url());
        let html = fetch_article(&test_client(), &url).await.unwrap();

        mock.assert_async().await;
        assert!(html.contains("The first paragraph"), "{html}");
    }

    #[test]
    fn test_window_title_names_the_open_article() {
        let uri = Some("https://example.com/private/article?token=secret");

        assert_eq!(window_title(None, None), "Lectern");
        assert_eq!(window_title(Some("A title"), uri), "A title — Lectern");
        assert_eq!(
            window_title(Some("Rust {} tricks"), uri),
            "Rust {} tricks — Lectern"
        );
        assert_eq!(window_title(Some("  "), uri), "Lectern");
        // An article may well be titled after the app.
        assert_eq!(window_title(Some("Lectern"), uri), "Lectern — Lectern");
    }

    #[test]
    fn test_window_title_never_shows_an_address() {
        // An untitled bookmark: its title is its URL.
        let uri = "https://example.com/private/article?token=secret";
        assert_eq!(window_title(Some(uri), Some(uri)), "Lectern");

        let saved = "example.com/private/article";
        assert_eq!(window_title(Some(saved), Some(saved)), "Lectern");
        assert_eq!(
            window_title(Some("http://example.org/other"), Some(uri)),
            "Lectern"
        );
    }

    #[test]
    fn test_header_title_names_the_open_article() {
        let uri = Some("https://example.com/private/article?token=secret");

        assert_eq!(header_title(None, None), "Lectern");
        assert_eq!(header_title(Some("A title"), uri), "A title");
        assert_eq!(header_title(Some("  A title \n"), uri), "A title");
        assert_eq!(header_title(Some("Rust {} tricks"), uri), "Rust {} tricks");
        assert_eq!(header_title(Some("Rust: a guide"), uri), "Rust: a guide");
        assert_eq!(header_title(Some(" "), uri), "Lectern");
        assert_eq!(header_title(Some("Lectern"), uri), "Lectern");
        assert_eq!(shown_title(Some("Lectern"), uri), Some("Lectern"));
        assert_eq!(shown_title(None, uri), None);
    }

    #[test]
    fn test_header_title_never_shows_an_address() {
        // An untitled bookmark: its title is its URL.
        let uri = "https://example.com/private/article?token=secret";
        assert_eq!(header_title(Some(uri), Some(uri)), "Lectern");
        assert_eq!(
            header_title(Some(&format!(" {uri} ")), Some(uri)),
            "Lectern"
        );

        // Not a web address, but the article's own: still not shown.
        let saved = "example.com/private/article";
        assert_eq!(header_title(Some(saved), Some(saved)), "Lectern");

        // A web address that is not the article's.
        assert_eq!(
            header_title(Some("http://example.org/other"), Some(uri)),
            "Lectern"
        );
    }

    #[gtk::test]
    fn test_a_long_title_does_not_widen_the_header() {
        let header = adw::WindowTitle::new(&header_title(None, None), "");
        let (short_minimum, _, _, _) = header.measure(gtk::Orientation::Horizontal, -1);

        let long_title = "A title much longer than any window is wide ".repeat(20);
        header.set_title(&header_title(Some(&long_title), None));
        let (long_minimum, long_natural, _, _) = header.measure(gtk::Orientation::Horizontal, -1);

        // The title ellipsizes: its minimum width does not grow with it, so
        // neither does the window's.
        assert!(
            long_minimum <= short_minimum,
            "minimum width grew from {short_minimum} to {long_minimum}"
        );
        assert!(long_natural > long_minimum);
    }

    #[test]
    fn test_only_the_latest_load_of_the_open_article_counts() {
        let mut current = CurrentArticle::default();

        let first_a = current.select("a".to_string());
        let b = current.select("b".to_string());
        let second_a = current.select("a".to_string());

        // A late failure of the first load of A does not hide the second.
        assert!(!current.is_latest(first_a));
        assert!(!current.is_latest(b));
        assert!(current.is_latest(second_a));
        assert_eq!(current.item_id(), Some("a"));

        current.clear();
        assert!(!current.is_latest(second_a));
        assert_eq!(current.item_id(), None);
    }

    #[test]
    fn test_archiving_closes_only_the_archived_article() {
        let mut current = CurrentArticle::default();
        current.select("a".to_string());
        let b = current.select("b".to_string());

        // A was archived, but B opened before the reply came.
        assert!(!current.close_if("a"));
        assert_eq!(current.item_id(), Some("b"));
        assert!(current.is_latest(b));

        assert!(current.close_if("b"));
        assert_eq!(current.item_id(), None);
        assert!(!current.is_latest(b));
    }

    #[test]
    fn test_only_web_addresses_go_to_the_browser() {
        assert_eq!(check_web_address("https://example.com/article"), Ok(()));
        assert_eq!(check_web_address("HTTP://example.com/article"), Ok(()));
        assert_eq!(
            check_web_address("file:///home/user/.ssh/id_ed25519"),
            Err("file".to_string())
        );
        assert_eq!(
            check_web_address("javascript:alert(1)"),
            Err("javascript".to_string())
        );
        assert_eq!(check_web_address("not a url"), Err("none".to_string()));
        assert_eq!(
            check_web_address("alice:secret@example.com"),
            Err("other".to_string())
        );
    }

    #[test]
    fn test_a_dismissed_or_cancelled_launch_is_not_a_failure() {
        let dismissed = glib::Error::new(gtk::DialogError::Dismissed, "dismissed");
        let cancelled = glib::Error::new(gtk::DialogError::Cancelled, "cancelled");
        let io_cancelled = glib::Error::new(gio::IOErrorEnum::Cancelled, "cancelled");

        assert_eq!(launch_failure(&dismissed), None);
        assert_eq!(launch_failure(&cancelled), None);
        assert_eq!(launch_failure(&io_cancelled), None);
    }

    #[test]
    fn test_a_failed_launch_reports_the_error_domain_only() {
        let failed = glib::Error::new(
            gtk::DialogError::Failed,
            "could not open https://example.com/private/article",
        );

        assert_eq!(
            launch_failure(&failed).as_deref(),
            Some("gtk-dialog-error-quark")
        );
    }

    #[test]
    fn test_scraped_article_debug_shows_only_the_length() {
        let message = CommandMsg::ScrapedArticle {
            load: ArticleLoad(7),
            html: ArticleHtml("<p>Private text</p>".to_string()),
        };

        let debug = format!("{message:?}");

        assert_eq!(
            debug,
            "ScrapedArticle { load: ArticleLoad(7), html: ArticleHtml(19 bytes) }"
        );
    }

    /// Checks that `result` failed at the step `step` names, for the reason
    /// `reason` gives (the error chain, `step: cause`), and that no text of
    /// `hidden` (the URL and its parts) is in the chain or the `Debug`
    /// output.
    fn assert_fails_at(
        result: anyhow::Result<String>,
        step: &str,
        reason: Option<&str>,
        hidden: &[&str],
    ) {
        let Err(error) = result else {
            panic!("the article should not load");
        };
        assert_eq!(error.to_string(), step);
        let chain = format!("{error:#}");
        if let Some(reason) = reason {
            assert_eq!(chain, format!("{step}: {reason}"));
        }
        let debug = format!("{error:?}");
        for text in hidden {
            assert!(!chain.contains(text), "{chain}");
            assert!(!debug.contains(text), "{debug}");
        }
    }

    /// Serves `path` with `status`, `content_type` and `body`, fetches it,
    /// and checks that it fails at the download, for `reason`, with no part
    /// of the URL in the error.
    async fn assert_download_fails(
        path: &str,
        status: usize,
        content_type: Option<&str>,
        body: &str,
        reason: &str,
    ) {
        let mut server = mockito::Server::new_async().await;
        let mut mock = server.mock("GET", path).with_status(status).with_body(body);
        if let Some(content_type) = content_type {
            mock = mock.with_header("content-type", content_type);
        }
        let mock = mock.create_async().await;

        let url = format!("{}{path}", server.url());
        let result = fetch_article(&test_client(), &url).await;

        mock.assert_async().await;
        let address = server.host_with_port();
        assert_fails_at(
            result,
            "could not download the article",
            Some(reason),
            &[&url, &address, path],
        );
    }

    #[tokio::test]
    async fn test_fetch_article_fails_on_a_bad_url() {
        let result = fetch_article(&test_client(), "not a url").await;

        assert_fails_at(
            result,
            "the article URL does not parse",
            None,
            &["not a url"],
        );
    }

    #[tokio::test]
    async fn test_fetch_article_fails_when_the_download_fails() {
        assert_download_fails(
            "/missing",
            404,
            Some("text/html"),
            "<html><body>Not found</body></html>",
            "the server answered 404 Not Found",
        )
        .await;
    }

    #[tokio::test]
    async fn test_fetch_article_names_a_refusal() {
        assert_download_fails(
            "/refused",
            406,
            Some("text/html"),
            "<html><body>Not acceptable</body></html>",
            "the server answered 406 Not Acceptable",
        )
        .await;
    }

    #[tokio::test]
    async fn test_fetch_article_fails_on_a_page_that_is_not_html() {
        assert_download_fails(
            "/paper",
            200,
            Some("application/pdf"),
            "%PDF-1.7",
            "the server sent application/pdf, not HTML",
        )
        .await;
    }

    #[tokio::test]
    async fn test_fetch_article_fails_on_an_empty_page() {
        assert_download_fails(
            "/nothing",
            200,
            Some("text/html; charset=utf-8"),
            "",
            "the page is empty",
        )
        .await;
    }

    #[tokio::test]
    async fn test_fetch_article_fails_on_a_page_that_is_not_a_web_one() {
        let url = "file:///home/user/private/article.html";
        let result = fetch_article(&test_client(), url).await;

        assert_fails_at(
            result,
            "could not download the article",
            Some("the address is not a web address"),
            &[url, "/home/user", "article.html"],
        );
    }

    #[tokio::test]
    async fn test_fetch_article_fails_when_nothing_is_readable() {
        let mut server = mockito::Server::new_async().await;
        let mock = server
            .mock("GET", "/empty")
            .with_status(200)
            .with_header("content-type", "text/html")
            .with_body("<html><body></body></html>")
            .create_async()
            .await;

        let url = format!("{}/empty", server.url());
        let result = fetch_article(&test_client(), &url).await;

        mock.assert_async().await;
        let address = server.host_with_port();
        assert_fails_at(
            result,
            "could not extract the article",
            None,
            &[&url, &address, "/empty"],
        );
    }
}
