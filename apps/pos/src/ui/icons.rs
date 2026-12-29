//! The app's icons: Lucide (ISC licence, `assets/icons/LICENSE`). They are decoration: every
//! control has a name of its own.

use nsh_core::prelude::*;
use pos_domain::catalog::Glyph;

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
    FLASHLIGHT = "icons/flashlight.svg",
    FLASHLIGHT_OFF = "icons/flashlight-off.svg",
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
    STAR = "icons/star.svg",
    IMAGES = "icons/images.svg",
    WAND_SPARKLES = "icons/wand-sparkles.svg",
    PALETTE = "icons/palette.svg",
    FLAG = "icons/flag.svg",
    LAYERS = "icons/layers.svg",
    PACKAGE_X = "icons/package-x.svg",
}

macro_rules! glyphs {
    ($($name:ident = $file:literal),* $(,)?) => {
        /// The picture of a kind of product.
        pub fn glyph(of: Glyph) -> ImageAsset {
            match of { $(Glyph::$name => asset!($file),)* }
        }

        #[cfg(test)]
        const FILES: &[(Glyph, &str)] = &[$((Glyph::$name, $file)),*];
    };
}

glyphs! {
    Audio = "icons/headphones.svg",
    Baby = "icons/baby.svg",
    Bag = "icons/shopping-bag.svg",
    Banana = "icons/banana.svg",
    Battery = "icons/battery.svg",
    Beauty = "icons/sparkles.svg",
    Beer = "icons/beer.svg",
    Bicycle = "icons/bike.svg",
    Biscuit = "icons/cookie.svg",
    Book = "icons/book-open.svg",
    Bread = "icons/croissant.svg",
    Building = "icons/brick-wall.svg",
    Cake = "icons/cake-slice.svg",
    Chicken = "icons/drumstick.svg",
    Citrus = "icons/citrus.svg",
    Cleaning = "icons/spray-can.svg",
    Clothes = "icons/shirt.svg",
    Coconut = "icons/tree-palm.svg",
    Computer = "icons/monitor.svg",
    Delivery = "icons/truck.svg",
    Egg = "icons/egg.svg",
    FastFood = "icons/sandwich.svg",
    Fire = "icons/flame.svg",
    FirstAid = "icons/bandage.svg",
    Fish = "icons/fish.svg",
    Flower = "icons/flower-2.svg",
    Fruit = "icons/apple.svg",
    Furniture = "icons/sofa.svg",
    Gift = "icons/gift.svg",
    Goods = "icons/package.svg",
    Grain = "icons/wheat.svg",
    Grape = "icons/grape.svg",
    Greens = "icons/salad.svg",
    Grocery = "icons/shopping-basket.svg",
    Hair = "icons/scissors.svg",
    HotDrink = "icons/coffee.svg",
    IceCream = "icons/ice-cream-cone.svg",
    Jewellery = "icons/gem.svg",
    Kitchen = "icons/utensils.svg",
    Laundry = "icons/washing-machine.svg",
    Light = "icons/lightbulb.svg",
    Meal = "icons/soup.svg",
    Meat = "icons/beef.svg",
    Medicine = "icons/pill.svg",
    Milk = "icons/milk.svg",
    Newspaper = "icons/newspaper.svg",
    Nut = "icons/nut.svg",
    Oil = "icons/droplet.svg",
    Paint = "icons/paint-roller.svg",
    Paper = "icons/file-text.svg",
    Pen = "icons/pen.svg",
    Pencil = "icons/pencil.svg",
    Pet = "icons/paw-print.svg",
    Phone = "icons/smartphone.svg",
    Plant = "icons/sprout.svg",
    Power = "icons/plug.svg",
    Pulse = "icons/bean.svg",
    Repair = "icons/wrench.svg",
    Service = "icons/briefcase.svg",
    Shoes = "icons/footprints.svg",
    Smoking = "icons/cigarette.svg",
    Snack = "icons/popcorn.svg",
    Soap = "icons/soap-dispenser-droplet.svg",
    SoftDrink = "icons/cup-soda.svg",
    Spice = "icons/leaf.svg",
    Sweet = "icons/candy.svg",
    Ticket = "icons/ticket.svg",
    Toilet = "icons/toilet.svg",
    Tool = "icons/hammer.svg",
    Toothcare = "icons/toothbrush.svg",
    Toy = "icons/toy-brick.svg",
    Umbrella = "icons/umbrella.svg",
    Vegetable = "icons/carrot.svg",
    Vehicle = "icons/car.svg",
    Watch = "icons/watch.svg",
    Water = "icons/glass-water.svg",
    Wine = "icons/wine.svg",
}

/// An icon in the colour of `color`.
pub fn icon(src: ImageAsset, color: impl Fn() -> AdaptiveColor + 'static) -> nsh_core::element::Image {
    image(src).size(px(16.0)).flex_shrink(0.0).tint_color(color)
}

/// An icon in the text's secondary colour.
pub fn quiet_icon(src: ImageAsset) -> nsh_core::element::Image {
    icon(src, || nsh_base::theme().muted_foreground)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A glyph is stored and synced by its code, and the code names its file.
    #[test]
    fn a_glyph_shows_the_file_its_code_names() {
        for (glyph, file) in FILES {
            assert_eq!(*file, format!("icons/{}.svg", glyph.code()));
        }
        assert_eq!(FILES.len(), Glyph::ALL.len());
    }
}
