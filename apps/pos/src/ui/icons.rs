//! The app's icons: Lucide (ISC licence, `assets/icons/LICENSE`). They are decoration: every
//! control has a name of its own.

use nsh_core::prelude::*;

macro_rules! icons {
    ($($name:ident = $file:literal),* $(,)?) => {
        $(pub const $name: ImageAsset = asset!($file);)*
    };
}

icons! {
    ARROW_LEFT = "icons/arrow-left.svg",
    ARROW_RIGHT_LEFT = "icons/arrow-right-left.svg",
    ARROW_RIGHT = "icons/arrow-right.svg",
    BADGE_PERCENT = "icons/badge-percent.svg",
    BAN = "icons/ban.svg",
    BANKNOTE = "icons/banknote.svg",
    BELL = "icons/bell.svg",
    BOXES = "icons/boxes.svg",
    BUILDING = "icons/building.svg",
    CALENDAR = "icons/calendar.svg",
    CAMERA = "icons/camera.svg",
    CHART_COLUMN = "icons/chart-column.svg",
    CHECK = "icons/check.svg",
    CHEVRON_DOWN = "icons/chevron-down.svg",
    CHEVRON_LEFT = "icons/chevron-left.svg",
    CHEVRON_RIGHT = "icons/chevron-right.svg",
    CHEVRON_UP = "icons/chevron-up.svg",
    CIRCLE_ALERT = "icons/circle-alert.svg",
    CIRCLE_CHECK = "icons/circle-check.svg",
    CIRCLE_HELP = "icons/circle-help.svg",
    CIRCLE_PAUSE = "icons/circle-pause.svg",
    CLIPBOARD_LIST = "icons/clipboard-list.svg",
    CLOCK = "icons/clock.svg",
    CLOUD_OFF = "icons/cloud-off.svg",
    CLOUD = "icons/cloud.svg",
    CORNER_DOWN_LEFT = "icons/corner-down-left.svg",
    CREDIT_CARD = "icons/credit-card.svg",
    DATABASE = "icons/database.svg",
    DELETE = "icons/delete.svg",
    DOWNLOAD = "icons/download.svg",
    ELLIPSIS = "icons/ellipsis.svg",
    EXTERNAL_LINK = "icons/external-link.svg",
    FILE_DOWN = "icons/file-down.svg",
    FILE_SPREADSHEET = "icons/file-spreadsheet.svg",
    FILE_TEXT = "icons/file-text.svg",
    FLASK_CONICAL = "icons/flask-conical.svg",
    FOLDER_TREE = "icons/folder-tree.svg",
    GAUGE = "icons/gauge.svg",
    HARD_DRIVE = "icons/hard-drive.svg",
    HISTORY = "icons/history.svg",
    IMAGE = "icons/image.svg",
    INBOX = "icons/inbox.svg",
    INFO = "icons/info.svg",
    KEY_ROUND = "icons/key-round.svg",
    KEYBOARD = "icons/keyboard.svg",
    LANDMARK = "icons/landmark.svg",
    LANGUAGES = "icons/languages.svg",
    LAYOUT_GRID = "icons/layout-grid.svg",
    LIFE_BUOY = "icons/life-buoy.svg",
    LINK = "icons/link.svg",
    LOCK_OPEN = "icons/lock-open.svg",
    LOADER_CIRCLE = "icons/loader-circle.svg",
    LOCK = "icons/lock.svg",
    LOG_OUT = "icons/log-out.svg",
    MAIL = "icons/mail.svg",
    MAP_PIN = "icons/map-pin.svg",
    MINUS = "icons/minus.svg",
    MONITOR = "icons/monitor.svg",
    PACKAGE_MINUS = "icons/package-minus.svg",
    PACKAGE_PLUS = "icons/package-plus.svg",
    PACKAGE_SEARCH = "icons/package-search.svg",
    PACKAGE = "icons/package.svg",
    PANEL_LEFT = "icons/panel-left.svg",
    PENCIL = "icons/pencil.svg",
    PERCENT = "icons/percent.svg",
    PLAY = "icons/play.svg",
    PLUG = "icons/plug.svg",
    PLUS = "icons/plus.svg",
    POWER = "icons/power.svg",
    PRINTER = "icons/printer.svg",
    RECEIPT = "icons/receipt.svg",
    QR_CODE = "icons/qr-code.svg",
    REFRESH_CW = "icons/refresh-cw.svg",
    ROTATE_CCW = "icons/rotate-ccw.svg",
    SAVE = "icons/save.svg",
    SCALE = "icons/scale.svg",
    SCAN_BARCODE = "icons/scan-barcode.svg",
    SEARCH = "icons/search.svg",
    SETTINGS = "icons/settings.svg",
    SHIELD_CHECK = "icons/shield-check.svg",
    SHOPPING_CART = "icons/shopping-cart.svg",
    SMARTPHONE = "icons/smartphone.svg",
    STORE = "icons/store.svg",
    TAG = "icons/tag.svg",
    TRASH_2 = "icons/trash-2.svg",
    TRIANGLE_ALERT = "icons/triangle-alert.svg",
    TRUCK = "icons/truck.svg",
    UNDO_2 = "icons/undo-2.svg",
    USB = "icons/usb.svg",
    USER_PLUS = "icons/user-plus.svg",
    USER = "icons/user.svg",
    USERS = "icons/users.svg",
    WALLET = "icons/wallet.svg",
    WIFI = "icons/wifi.svg",
    X = "icons/x.svg",
}

/// An icon in the colour of `color`.
pub fn icon(src: ImageAsset, color: impl Fn() -> AdaptiveColor + 'static) -> impl IntoElement {
    image(src).size(px(16.0)).flex_shrink(0.0).tint_color(color)
}

/// An icon in the text's secondary colour.
pub fn quiet_icon(src: ImageAsset) -> impl IntoElement {
    icon(src, || nsh_base::theme().muted_foreground)
}
