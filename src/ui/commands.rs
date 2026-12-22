//! Shared command identities for native menus and the ribbon.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Command {
    Library,
    Overview,
    Processing,
    Review,
    Timeline,
    Examples,
    Ocr,
    Settings,
    Whisper,
    Storage,
    Qwen,
    Thermal,
    PhotoPrism,
    Diagnostics,
    RunDiagnostics,
    ChooseSource,
    ChooseOutput,
    RefreshLibrary,
    RefreshResults,
    RunSelected,
    RunAll,
    Retry,
    Pause,
    Cancel,
    Search,
}

#[derive(Clone, Copy)]
pub struct CommandItem {
    pub command: Command,
    pub label: &'static str,
    pub shortcut: &'static str,
}

macro_rules! item {
    ($command:ident, $label:literal) => {
        item!($command, $label, "")
    };
    ($command:ident, $label:literal, $key:literal) => {
        CommandItem {
            command: Command::$command,
            label: $label,
            shortcut: $key,
        }
    };
}

pub const SETTINGS: CommandItem = item!(Settings, "Settings…", ",");
pub const GROUPS: &[(&str, &[CommandItem])] = &[
    (
        "File",
        &[
            item!(ChooseSource, "Choose source folder…"),
            item!(ChooseOutput, "Choose output folder…"),
            item!(RefreshLibrary, "Refresh library"),
            item!(RefreshResults, "Refresh saved results"),
        ],
    ),
    (
        "View",
        &[
            item!(Library, "Media library"),
            item!(Overview, "Overview"),
            item!(Processing, "Processing and logs"),
            item!(Review, "Classification review"),
            item!(Timeline, "Text and timeline"),
            item!(Examples, "Examples"),
        ],
    ),
    (
        "Processing",
        &[
            item!(RunSelected, "Run selected stages"),
            item!(RunAll, "Run all stages"),
            item!(Retry, "Retry or resume"),
            item!(Pause, "Pause after current recording"),
            item!(Cancel, "Cancel active job"),
        ],
    ),
    (
        "Search",
        &[
            item!(Search, "Search and explore", "f"),
            item!(Timeline, "Search transcript and OCR"),
        ],
    ),
    (
        "Help",
        &[
            item!(Diagnostics, "Diagnostics"),
            item!(RunDiagnostics, "Run diagnostics"),
            item!(Whisper, "Whisper settings"),
            item!(Ocr, "Video and image OCR"),
            item!(Storage, "Storage"),
            item!(Qwen, "Qwen"),
            item!(Thermal, "Thermal and GPU"),
            item!(PhotoPrism, "PhotoPrism"),
        ],
    ),
];

pub const RIBBON_TABS: &[(&str, &[Command])] = &[
    (
        "Home",
        &[
            Command::Library,
            Command::Overview,
            Command::ChooseSource,
            Command::RefreshLibrary,
            Command::Search,
        ],
    ),
    (
        "Processing",
        &[
            Command::RunSelected,
            Command::RunAll,
            Command::Retry,
            Command::Pause,
            Command::Cancel,
            Command::Processing,
        ],
    ),
    ("Whisper", &[Command::Whisper]),
    ("Vision & OCR", &[Command::Qwen, Command::Ocr]),
    (
        "Storage",
        &[
            Command::ChooseSource,
            Command::ChooseOutput,
            Command::Storage,
            Command::PhotoPrism,
        ],
    ),
    ("Review", &[Command::Review, Command::Timeline]),
    (
        "View",
        &[Command::Library, Command::Overview, Command::Examples],
    ),
    (
        "Tools",
        &[
            Command::Diagnostics,
            Command::RunDiagnostics,
            Command::Thermal,
            Command::Settings,
        ],
    ),
];

pub fn item_for(command: Command) -> &'static CommandItem {
    if command == Command::Settings {
        return &SETTINGS;
    }
    GROUPS
        .iter()
        .flat_map(|(_, items)| items.iter())
        .find(|item| item.command == command)
        .expect("Every ribbon command has a catalog entry")
}

/// Native menus and other presenters supply the same actual enablement predicate.
pub fn ribbon(
    ui: &mut eframe::egui::Ui,
    group: &str,
    enabled: impl Fn(Command) -> bool,
) -> Option<Command> {
    let (_, items) = RIBBON_TABS.iter().find(|(label, _)| *label == group)?;
    let mut clicked = None;
    ui.horizontal_wrapped(|ui| {
        for command in *items {
            let item = item_for(*command);
            if ui
                .add_enabled(
                    enabled(item.command),
                    eframe::egui::Button::image_and_text(
                        super::icons::command_image(ui, item.command),
                        item.label,
                    )
                    .min_size(eframe::egui::vec2(0., 32.)),
                )
                .clicked()
            {
                clicked = Some(item.command);
            }
        }
    });
    clicked
}
