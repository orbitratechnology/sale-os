//! What a product looks like when nobody took its photo: an icon and a colour (CAT-010).
//!
//! Most shops never add photos, so every product gets a picture from its own name. The first of
//! these that says something wins: what was chosen on the product, what was chosen on its
//! category (or that category's parents), a word in its name, a word in its category's name, and
//! last a general picture for goods or services. A photo, when there is one, goes on top of all
//! of this and is kept apart (it stays on the till that took it).

use super::product::ProductType;
use crate::ProductId;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::HashMap;
use std::sync::LazyLock;

/// A quiet colour for a kind of product. Never a status: green here does not mean "good".
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum Tint {
    Slate,
    Blue,
    Teal,
    Green,
    Amber,
    Clay,
    Rose,
    Violet,
}

impl Tint {
    pub const ALL: [Tint; 8] = [
        Tint::Slate,
        Tint::Blue,
        Tint::Teal,
        Tint::Green,
        Tint::Amber,
        Tint::Clay,
        Tint::Rose,
        Tint::Violet,
    ];

    pub const fn code(self) -> &'static str {
        match self {
            Tint::Slate => "slate",
            Tint::Blue => "blue",
            Tint::Teal => "teal",
            Tint::Green => "green",
            Tint::Amber => "amber",
            Tint::Clay => "clay",
            Tint::Rose => "rose",
            Tint::Violet => "violet",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.code() == code)
    }
}

/// Written as its code; an unknown code is an error, so use [`known`] where a newer till may
/// have written one this version has not heard of.
macro_rules! as_code {
    ($($type:ty),*) => {$(
        impl Serialize for $type {
            fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.serialize_str(self.code())
            }
        }
        impl<'de> Deserialize<'de> for $type {
            fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let code = String::deserialize(d)?;
                Self::from_code(&code).ok_or_else(|| serde::de::Error::custom(format!("unknown code {code:?}")))
            }
        }
        impl Coded for $type {
            fn known(code: &str) -> Option<Self> {
                Self::from_code(code)
            }
        }
    )*};
}
as_code!(Tint, Glyph);

/// Something written down as a short code.
pub trait Coded: Sized {
    fn known(code: &str) -> Option<Self>;
}

/// For `#[serde(deserialize_with)]`: a code this version does not know reads as "none chosen",
/// so the product falls back to its automatic picture instead of being refused.
pub fn known<'de, D: Deserializer<'de>, T: Coded>(d: D) -> Result<Option<T>, D::Error> {
    Ok(Option::<String>::deserialize(d)?.and_then(|code| T::known(&code)))
}

macro_rules! glyphs {
    ($($name:ident $code:literal $tint:ident [$en:literal] [$si:literal] [$ta:literal],)*) => {
        /// An icon for a kind of product. The code is the icon's file name.
        #[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
        pub enum Glyph { $($name,)* }

        impl Glyph {
            /// In the order the icon picker shows them: food first, services last.
            pub const ALL: &'static [Glyph] = &[$(Glyph::$name,)*];

            pub const fn code(self) -> &'static str {
                match self { $(Glyph::$name => $code,)* }
            }

            /// The colour it has until someone picks another.
            pub const fn tint(self) -> Tint {
                match self { $(Glyph::$name => Tint::$tint,)* }
            }

            /// Words that mean this kind of product, separated by commas, in English, Sinhala
            /// and Tamil. The first of each is also its name.
            const fn words(self) -> [&'static str; 3] {
                match self { $(Glyph::$name => [$en, $si, $ta],)* }
            }
        }
    };
}

glyphs! {
    Milk "milk" Blue
        ["milk, dairy, yoghurt, yogurt, curd, cheese, butter, margarine"]
        ["කිරි, කිරිපිටි, කිරි පිටි, යෝගට්, මීකිරි, චීස්, බටර්"]
        ["பால், பால்மா, பால் மாவு, தயிர், யோகட், சீஸ், வெண்ணெய்"],
    Egg "egg" Amber ["egg"] ["බිත්තර"] ["முட்டை"],
    Grain "wheat" Amber
        ["rice, flour, wheat, grain, basmati, samba, cereal, oats"]
        ["සහල්, හාල්, පිටි, තිරිඟු, බත්, ධාන්‍ය"]
        ["அரிசி, மாவு, கோதுமை, தானியம்"],
    Pulse "bean" Clay
        ["dhal, dal, lentil, bean, chickpea, gram, pea, soya"]
        ["පරිප්පු, කඩල, මුං, කව්පි, බෝංචි, සෝයා"]
        ["பருப்பு, கடலை, பயறு, சோயா"],
    Nut "nut" Clay
        ["nut, cashew, peanut, almond"]
        ["කජු, රටකජු"]
        ["முந்திரி, வேர்க்கடலை, நிலக்கடலை, பாதாம்"],
    Vegetable "carrot" Clay
        ["vegetable, carrot, potato, onion, tomato, beetroot, pumpkin, garlic, brinjal"]
        ["එළවළු, කැරට්, අල, අර්තාපල්, ලූනු, ළූණු, තක්කාලි, වට්ටක්කා"]
        ["காய்கறி, கேரட், உருளைக்கிழங்கு, வெங்காயம், தக்காளி, பூண்டு, மரக்கறி"],
    Greens "salad" Green
        ["greens, salad, lettuce, cabbage, spinach, leeks"]
        ["පලා, කොළ එළවළු, ගෝවා, සලාද, ලීක්ස්"]
        ["கீரை, முட்டைக்கோஸ், கோவா, சாலட்"],
    Banana "banana" Amber
        ["banana, plantain, ambul"]
        ["කෙසෙල්, ඇඹුල්, කෝලිකුට්ටු"]
        ["வாழைப்பழம், வாழை"],
    Fruit "apple" Rose
        ["fruit, apple, mango, papaya, pear, pineapple, guava, watermelon"]
        ["පලතුරු, ඇපල්, අඹ, පැපොල්, අන්නාසි, පේර"]
        ["பழம், பழங்கள், ஆப்பிள், மாம்பழம், பப்பாளி, அன்னாசி"],
    Citrus "citrus" Amber
        ["orange, lemon, lime, mandarin"]
        ["දොඩම්, දෙහි, ලෙමන්"]
        ["ஆரஞ்சு, எலுமிச்சை, தேசிக்காய்"],
    Grape "grape" Violet ["grape, raisin, dates"] ["මිදි, රටඉඳි"] ["திராட்சை, பேரீச்சம்பழம்"],
    Coconut "tree-palm" Green
        ["coconut, king coconut, coconut milk"]
        ["පොල්, තැඹිලි, පොල් කිරි"]
        ["தேங்காய், இளநீர், தேங்காய்ப்பால்"],
    Spice "leaf" Clay
        ["spice, chilli, chili, pepper, curry powder, curry leaves, turmeric, cinnamon, masala, cardamom, clove"]
        ["කුළුබඩු, මිරිස්, ගම්මිරිස්, තුනපහ, කහ, කහ කුඩු, කුරුඳු, කරපිංචා, එනසාල්, කරාබුනැටි"]
        ["மசாலா, மிளகாய், மிளகு, மஞ்சள், கறிவேப்பிலை, இலவங்கப்பட்டை, ஏலக்காய், வாசனைத்திரவியம்"],
    Oil "droplet" Amber
        ["oil, ghee, vinegar"]
        ["තෙල්, ගිතෙල්, විනාකිරි"]
        ["எண்ணெய், நெய், வினிகர்"],
    Grocery "shopping-basket" Slate
        ["grocery, sugar, salt, jaggery, sauce, jam, ketchup, honey, food"]
        ["සිල්ලර බඩු, සීනි, ලුණු, හකුරු, සෝස්, ජෑම්, මීපැණි, ආහාර"]
        ["மளிகை, சர்க்கரை, சீனி, உப்பு, சாஸ், ஜாம், தேன், உணவு"],
    Meat "beef" Rose
        ["meat, beef, mutton, pork, sausage, ham, bacon"]
        ["මස්, හරක් මස්, එළු මස්, සොසේජස්"]
        ["இறைச்சி, மாட்டிறைச்சி, ஆட்டிறைச்சி, சாசேஜ்"],
    Chicken "drumstick" Clay ["chicken, poultry"] ["කුකුල් මස්, චිකන්"] ["கோழி, சிக்கன்"],
    Fish "fish" Teal
        ["fish, tuna, sardine, salmon, prawn, shrimp, crab, mackerel, seafood"]
        ["මාළු, මාලු, ටින් මාළු, කරවල, ඉස්සෝ, හාල්මැස්සෝ, කකුළුවෝ"]
        ["மீன், கருவாடு, இறால், நெத்தலி, நண்டு"],
    Bread "croissant" Amber
        ["bread, loaf, bun, bakery, roti, toast, pastry, croissant, roll"]
        ["පාන්, බේකරි, බනිස්, රොටි, පේස්ට්‍රි, රෝල්ස්"]
        ["ரொட்டி, பாண், பேக்கரி, பணிஸ்"],
    Cake "cake-slice" Rose ["cake, muffin, cupcake, dessert, pudding"] ["කේක්, අතුරුපස, පුඩිං"] ["கேக், புட்டிங்"],
    Biscuit "cookie" Clay
        ["biscuit, cookie, cracker, wafer"]
        ["බිස්කට්, ක්‍රැකර්, වේෆර්"]
        ["பிஸ்கட், பிஸ்கெட், பிஸ்கட்டு"],
    Sweet "candy" Rose
        ["sweet, candy, toffee, chocolate, choc, chewing gum, gum, lollipop, confectionery"]
        ["රසකැවිලි, ටොෆි, චොකලට්, චුවින්ගම්"]
        ["மிட்டாய், இனிப்பு, சாக்லேட், டொபி"],
    Snack "popcorn" Amber
        ["snack, chips, crisps, popcorn, murukku, bites, papadam"]
        ["කෙටි කෑම, චිප්ස්, මුරුක්කු, පොප්කෝන්, පපඩම්"]
        ["நொறுக்குத்தீனி, சிப்ஸ், முறுக்கு, பாப்கார்ன், அப்பளம்"],
    IceCream "ice-cream-cone" Violet
        ["ice cream, icecream, ice"]
        ["අයිස්ක්‍රීම්, අයිස් ක්‍රීම්, අයිස්"]
        ["ஐஸ்கிரீம், ஐஸ் கிரீம், ஐஸ்"],
    Meal "soup" Amber
        ["meal, soup, noodles, pasta, curry, kottu, lunch, dinner, breakfast, fried rice, rice and curry"]
        ["කෑම, සුප්, නූඩ්ල්ස්, කොත්තු, පැස්ටා, ෆ්‍රයිඩ් රයිස්, බත් පැකට්"]
        ["சாப்பாடு, சூப், நூடுல்ஸ், கொத்து, பாஸ்தா, கறி"],
    FastFood "sandwich" Clay
        ["fast food, sandwich, burger, pizza, submarine, hot dog, shawarma, wrap"]
        ["ක්ෂණික ආහාර, සැන්ඩ්විච්, බර්ගර්, පීසා"]
        ["துரித உணவு, சாண்ட்விச், பர்கர், பீட்சா"],
    HotDrink "coffee" Clay
        ["tea, coffee, green tea, nescafe, milo, nestomalt, hot chocolate, espresso, latte, cappuccino"]
        ["තේ, තේ කොළ, කෝපි, මයිලෝ, නෙස්ටමෝල්ට්"]
        ["தேநீர், தேயிலை, காபி, கோப்பி, மைலோ"],
    SoftDrink "cup-soda" Rose
        ["soft drink, drink, beverage, cola, coke, pepsi, sprite, fanta, soda, juice, lemonade, ginger beer, cordial, smoothie, milkshake"]
        ["බීම, සිසිල් බීම, කෝලා, සෝඩා, යුෂ, ජූස්"]
        ["குளிர்பானம், பானம், பானங்கள், கோலா, சோடா, ஜூஸ், பழச்சாறு"],
    Water "glass-water" Blue
        ["water, mineral water, drinking water"]
        ["වතුර, ජලය, වතුර බෝතල්, බෝතල් කළ ජලය"]
        ["தண்ணீர், குடிநீர், நீர்"],
    Beer "beer" Amber ["beer, lager, stout, ale"] ["බියර්"] ["பியர்"],
    Wine "wine" Rose
        ["wine, liquor, arrack, whisky, whiskey, vodka, rum, gin, brandy, spirits"]
        ["වයින්, අරක්කු, මත්පැන්, විස්කි, වොඩ්කා, බ්‍රැන්ඩි"]
        ["வைன், மதுபானம், சாராயம், விஸ்கி"],
    Soap "soap-dispenser-droplet" Teal
        ["soap, shampoo, hand wash, handwash, body wash, face wash, conditioner, lotion, sanitiser, sanitizer, toiletries"]
        ["සබන්, ෂැම්පු, අත් සෝදන, ලෝෂන්"]
        ["சோப், சவர்க்காரம், ஷாம்பு, லோஷன்"],
    Toothcare "toothbrush" Blue
        ["toothpaste, toothbrush, tooth brush, tooth paste, mouthwash"]
        ["දන්තාලේප, දත් බුරුසු, දත් බෙහෙත්"]
        ["பற்பசை, பல்துலக்கி, பல் துலக்கி"],
    Cleaning "spray-can" Teal
        ["cleaning, household, cleaner, disinfectant, air freshener, insecticide, bleach, broom, mop, mosquito coil"]
        ["පිරිසිදු කිරීම, ගෘහස්ත, ගෙදර බඩු, විෂබීජ නාශක, කොස්ස, ඉදල, මදුරු දඟර"]
        ["சுத்தம், வீட்டுப் பொருட்கள், கிருமிநாசினி, துடைப்பம், கொசுவர்த்தி"],
    Laundry "washing-machine" Blue
        ["laundry, detergent, washing powder, soap powder, fabric softener, ironing"]
        ["රෙදි සේදීම, රෙදි සෝදන කුඩු, සබන් කුඩු"]
        ["சலவை, சலவைத்தூள், சோப்புத்தூள்"],
    Kitchen "utensils" Slate
        ["kitchen, dishwash, dishwashing, dish wash, dish washing, plate, cutlery, cup, mug, spoon, fork, knife, pot, pan, glass"]
        ["මුළුතැන්ගෙය, පිඟන්, කෝප්ප, හැඳි, පිහි, වීදුරු, භාජන"]
        ["சமையலறை, பாத்திரம், தட்டு, கோப்பை, கரண்டி, கத்தி"],
    Toilet "toilet" Slate
        ["toilet paper, tissue, toilet, bathroom, serviette, napkin"]
        ["ටිෂූ, වැසිකිළි, නාන කාමර"]
        ["கழிப்பறை, டிஷ்யூ, குளியலறை"],
    Baby "baby" Rose
        ["baby, diaper, nappy, infant, feeding bottle"]
        ["ළදරු, බබා, ඩයපර්"]
        ["குழந்தை, டயப்பர்"],
    Medicine "pill" Teal
        ["medicine, tablet, pharmacy, paracetamol, panadol, syrup, vitamin, capsule, balm, ointment"]
        ["බෙහෙත්, ඖෂධ, පැනඩෝල්, විටමින්, සිරප්"]
        ["மருந்து, மாத்திரை, பனடோல், விட்டமின்"],
    FirstAid "bandage" Rose
        ["first aid, bandage, plaster, mask, sanitary, glove, cotton wool"]
        ["ප්‍රථමාධාර, වෙළුම් පටි, ප්ලාස්ටර්, මුඛ ආවරණ, අත්වැසුම්"]
        ["முதலுதவி, பிளாஸ்டர், முகக்கவசம், கையுறை"],
    Beauty "sparkles" Rose
        ["beauty, cosmetic, makeup, perfume, face cream, cream, face powder, talcum powder, baby powder, lipstick, deodorant, cologne, facial"]
        ["රූපලාවන්‍ය, සුවඳ විලවුන්, ක්‍රීම්, ලිප්ස්ටික්"]
        ["அழகு, வாசனை, கிரீம், முகப்பூச்சு"],
    Hair "scissors" Violet
        ["hair, haircut, hair cut, salon, barber, shave, razor, tailoring, sewing, scissors"]
        ["කොණ්ඩා, කොණ්ඩය, රැවුල, සැලෝන්, මැසීම, කතුර"]
        ["முடி, முடிவெட்டு, சலூன், சவரம், தையல், கத்தரிக்கோல்"],
    Clothes "shirt" Violet
        ["clothing, shirt, t-shirt, tshirt, tee, clothes, garment, blouse, dress, frock, skirt, trouser, pants, jeans, shorts, sarong, saree, underwear"]
        ["ඇඳුම්, කමිස, ටී ෂර්ට්, ගවුම්, කලිසම්, සාරි, සරම්"]
        ["உடை, சட்டை, ஆடை, சேலை, புடவை, சாரம், கால்சட்டை"],
    Shoes "footprints" Clay
        ["shoes, shoe, slipper, sandal, sock, footwear, boot"]
        ["සපත්තු, සෙරෙප්පු, මේස්"]
        ["காலணி, செருப்பு, சப்பாத்து, காலுறை"],
    Bag "shopping-bag" Teal
        ["bag, handbag, backpack, shopping bag, carrier bag, purse, wallet, luggage"]
        ["බෑග්, මලු, පසුම්බි"]
        ["பை, பைகள், பணப்பை"],
    Umbrella "umbrella" Blue ["umbrella, raincoat"] ["කුඩ, වැහි කබා"] ["குடை, மழைக்கோட்டு"],
    Watch "watch" Slate ["watch, clock"] ["ඔරලෝසු"] ["கடிகாரம், கைக்கடிகாரம்"],
    Jewellery "gem" Violet
        ["jewellery, jewelry, ring, necklace, earring, bracelet, bangle, gold, silver, gem"]
        ["ස්වර්ණාභරණ, ආභරණ, මැණික්, මාල, වළලු"]
        ["நகை, தங்கம், வெள்ளி, மோதிரம், வளையல்"],
    Pen "pen" Blue
        ["stationery, pen, ballpoint, marker, highlighter, glue"]
        ["ලිපි ද්‍රව්‍ය, පෑන්, මාකර්, ගම්"]
        ["எழுதுபொருள், பேனா, மார்க்கர்"],
    Pencil "pencil" Amber
        ["pencil, eraser, sharpener, crayon, ruler"]
        ["පැන්සල්, මකන, පාට පැන්සල්"]
        ["பென்சில், அழிப்பான், வண்ணப் பென்சில்"],
    Book "book-open" Violet
        ["book, notebook, exercise book, diary, magazine, novel"]
        ["පොත්, අභ්‍යාස පොත්, දිනපොත්"]
        ["புத்தகம், கொப்பி, நோட்டு, நாட்குறிப்பு"],
    Paper "file-text" Slate
        ["paper, photocopy, photo copy, copy, printout, print, printing, envelope, file, laminating"]
        ["කඩදාසි, ඡායා පිටපත්, මුද්‍රණ, ලියුම් කවර"]
        ["காகிதம், நகல், அச்சு, கடித உறை"],
    Newspaper "newspaper" Slate ["newspaper, news paper"] ["පුවත්පත්, පත්තර, පත්තරේ"] ["செய்தித்தாள், பத்திரிகை"],
    Toy "toy-brick" Amber
        ["toy, game, doll, puzzle, balloon, ball"]
        ["සෙල්ලම් බඩු, බෝනික්කා, බැලූන්, බෝල"]
        ["பொம்மை, விளையாட்டு, பலூன், பந்து"],
    Gift "gift" Rose
        ["gift, gift card, voucher, gift voucher, hamper, greeting card"]
        ["තෑගි, වවුචර්, සුබපැතුම් පත්"]
        ["பரிசு, வவுச்சர், வாழ்த்து அட்டை"],
    Phone "smartphone" Blue
        ["phone, mobile, smartphone, reload, recharge, sim, sim card, top up, phone cover"]
        ["දුරකථන, ෆෝන්, රීලෝඩ්, සිම්"]
        ["தொலைபேசி, கைபேசி, போன், ரீலோட், சிம்"],
    Audio "headphones" Violet
        ["headphone, earphone, earbud, speaker, headset, radio"]
        ["හෙඩ්ෆෝන්, ඉයර්ෆෝන්, ස්පීකර්, රේඩියෝ"]
        ["ஹெட்போன், இயர்போன், ஸ்பீக்கர், வானொலி"],
    Computer "monitor" Slate
        ["computer, laptop, monitor, tv, television, keyboard, mouse, electronics, electronic"]
        ["පරිගණක, ලැප්ටොප්, රූපවාහිනී, ඉලෙක්ට්‍රොනික"]
        ["கணினி, மடிக்கணினி, தொலைக்காட்சி, மின்னணு"],
    Power "plug" Slate
        ["electrical, charger, cable, plug, adapter, adaptor, socket, wire, switch, extension cord, fan, iron"]
        ["විදුලි, චාජර්, කේබල්, වයර්, ප්ලග්, ස්විච්"]
        ["மின்சாதனம், சார்ஜர், கேபிள், வயர், சுவிட்ச்"],
    Battery "battery" Green ["battery, power bank"] ["බැටරි, පවර් බෑන්ක්"] ["பேட்டரி, பற்றரி, மின்கலம்"],
    Light "lightbulb" Amber
        ["light, bulb, led, lamp, candle, torch, tube light"]
        ["බල්බ්, විදුලි බුබුළු, ලාම්පු, ඉටිපන්දම්, ටෝච්"]
        ["விளக்கு, பல்பு, மின்குமிழ், மெழுகுவர்த்தி, டார்ச்"],
    Fire "flame" Rose
        ["gas, match, matches, matchbox, lighter, firewood, charcoal, incense, joss stick"]
        ["ගෑස්, ගිනිකූරු, ගිනිපෙට්ටි, ලයිටර්, දර, හඳුන්කූරු"]
        ["எரிவாயு, கேஸ், தீப்பெட்டி, லைட்டர், விறகு, ஊதுபத்தி"],
    Smoking "cigarette" Slate
        ["cigarette, tobacco, beedi, cigar"]
        ["සිගරට්, දුම්කොළ, බීඩි"]
        ["சிகரெட், புகையிலை, பீடி"],
    Tool "hammer" Slate
        ["hardware, hammer, nail, screw, tool, drill, saw, bolt"]
        ["දෘඩාංග, මිටිය, ඇණ, මෙවලම්, ඉස්කුරුප්පු"]
        ["வன்பொருள், சுத்தியல், ஆணி, கருவி, திருகு"],
    Repair "wrench" Blue
        ["repair, spanner, spare part, spare, fitting, installation, maintenance, plumbing, pipe"]
        ["අලුත්වැඩියා, අමතර කොටස්, සවි කිරීම, නඩත්තු"]
        ["பழுதுபார்ப்பு, திருத்தம், உதிரிப்பாகம், பராமரிப்பு"],
    Paint "paint-roller" Violet ["paint, varnish, primer, thinner"] ["තීන්ත, වාර්නිෂ්"] ["வண்ணப்பூச்சு, பெயிண்ட், வார்னிஷ்"],
    Building "brick-wall" Clay
        ["building materials, cement, brick, sand, tile, roofing, concrete"]
        ["ගොඩනැගිලි ද්‍රව්‍ය, සිමෙන්ති, ගඩොල්, වැලි, උළු"]
        ["கட்டுமானப் பொருட்கள், சிமெந்து, சிமெண்ட், செங்கல், மணல், ஓடு"],
    Vehicle "car" Slate
        ["vehicle, car, tyre, tire, engine oil, motor, van, car wash, petrol, diesel"]
        ["වාහන, කාර්, ටයර්, එන්ජින් ඔයිල්, පෙට්‍රල්, ඩීසල්"]
        ["வாகனம், கார், டயர், இன்ஜின் ஆயில், பெட்ரோல், டீசல்"],
    Bicycle "bike" Teal ["bicycle, bike, cycle"] ["බයිසිකල්, පාපැදි"] ["சைக்கிள், மிதிவண்டி"],
    Plant "sprout" Green
        ["plant, seed, fertiliser, fertilizer, garden, compost"]
        ["පැළ, බීජ, පොහොර, ගෙවතු"]
        ["செடி, விதை, உரம், தோட்டம்"],
    Flower "flower-2" Rose ["flower, bouquet, rose, garland"] ["මල්, රෝස මල්, මල් මාල"] ["மலர், பூக்கள், பூ, பூங்கொத்து"],
    Pet "paw-print" Clay
        ["pet, dog, cat, dog food, cat food, pet food, bird food"]
        ["සුරතල් සතුන්, බලු කෑම, පූස් කෑම"]
        ["செல்லப்பிராணி, நாய், பூனை"],
    Furniture "sofa" Clay
        ["furniture, chair, table, bed, mattress, pillow, sofa, cupboard, curtain, bed sheet, towel"]
        ["ගෘහ භාණ්ඩ, පුටු, මේස, ඇඳ, මෙට්ට, කොට්ට, තිර රෙදි, තුවා"]
        ["தளபாடம், நாற்காலி, மேசை, கட்டில், மெத்தை, தலையணை, துண்டு"],
    Delivery "truck" Blue
        ["delivery, transport, courier, shipping, postage"]
        ["බෙදාහැරීම, ප්‍රවාහන, කුරියර්"]
        ["விநியோகம், டெலிவரி, போக்குவரத்து, கூரியர்"],
    Ticket "ticket" Violet
        ["ticket, entry, booking, pass, lottery"]
        ["ටිකට්, ප්‍රවේශ පත්‍ර, ලොතරැයි"]
        ["டிக்கெட், நுழைவுச்சீட்டு, லாட்டரி"],
    Service "briefcase" Teal
        ["service, fee, charge, consultation, labour, rental, rent"]
        ["සේවා, ගාස්තු, උපදේශන, කුලිය"]
        ["சேவை, கட்டணம், ஆலோசனை, வாடகை"],
    Goods "package" Slate ["goods, item, product, box, packet"] ["භාණ්ඩ, අයිතම, පෙට්ටි"] ["பொருள், பொருட்கள், பெட்டி"],
}

/// Languages a glyph has a name in.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Tongue {
    English,
    Sinhala,
    Tamil,
}

impl Glyph {
    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|g| g.code() == code)
    }

    /// What to call it, for the picker and for screen readers.
    pub fn name(self, tongue: Tongue) -> String {
        let words = self.words()[tongue as usize];
        let first = words.split(',').next().unwrap_or_default().trim();
        let mut letters = first.chars();
        match letters.next() {
            Some(c) => c.to_uppercase().chain(letters).collect(),
            None => String::new(),
        }
    }

    /// Whether what was typed into the picker's search means this one, in any language.
    pub fn answers(self, typed: &str) -> bool {
        let typed = plain(typed);
        let typed = typed.trim();
        typed.is_empty()
            || self.words().iter().flat_map(|w| w.split(',')).any(|w| {
                plain(w).split_whitespace().any(|part| part.starts_with(typed))
                    || plain(w).trim().starts_with(typed)
            })
    }

    /// The kind of product a name talks about, if one of its words is known.
    ///
    /// All three languages put what a thing *is* last ("milk chocolate" is chocolate, "chocolate
    /// milk" is milk), so the last known word wins, and the longest phrase ending there. What
    /// follows "with", "in" or "for" only describes it, and counts when nothing before it does.
    pub fn of(name: &str) -> Option<Glyph> {
        let name = plain(name);
        let words: Vec<&str> = name.split_whitespace().collect();
        let told = words
            .iter()
            .skip(1)
            .position(|w| matches!(*w, "with" | "in" | "for"));
        let (thing, about) = words.split_at(told.map_or(words.len(), |i| i + 1));
        last_known(thing).or_else(|| last_known(about))
    }
}

/// Lower case, with punctuation as spaces. Joiners are dropped: the same Sinhala word is typed
/// with and without them.
fn plain(text: &str) -> String {
    text.chars()
        .filter(|c| !matches!(c, '\u{200c}' | '\u{200d}' | '\''))
        .map(|c| {
            if c.is_ascii_punctuation() || c.is_whitespace() {
                ' '
            } else {
                c
            }
        })
        .flat_map(char::to_lowercase)
        .collect()
}

/// Longest phrase in the word lists.
const LONGEST: usize = 4;

struct Words {
    exact: HashMap<String, Glyph>,
    /// Sinhala and Tamil words take endings, so a word that starts with one of these counts too.
    stems: Vec<(String, Glyph)>,
}

static WORDS: LazyLock<Words> = LazyLock::new(|| {
    let mut exact = HashMap::new();
    let mut stems = Vec::new();
    for &glyph in Glyph::ALL {
        for (i, words) in glyph.words().iter().enumerate() {
            for word in words.split(',') {
                let word = plain(word).split_whitespace().collect::<Vec<_>>().join(" ");
                if i > 0 && !word.contains(' ') && word.chars().count() >= 4 {
                    stems.push((word.clone(), glyph));
                }
                exact.entry(word).or_insert(glyph);
            }
        }
    }
    stems.sort_by_key(|(word, _)| std::cmp::Reverse(word.len()));
    Words { exact, stems }
});

fn last_known(words: &[&str]) -> Option<Glyph> {
    (1..=words.len()).rev().find_map(|end| {
        (1..=LONGEST.min(end))
            .rev()
            .find_map(|long| known_word(&words[end - long..end].join(" ")))
    })
}

fn known_word(word: &str) -> Option<Glyph> {
    let known = |w: &str| WORDS.exact.get(w).copied();
    if let Some(glyph) = known(word) {
        return Some(glyph);
    }
    if word.is_ascii() {
        // "biscuits", "tomatoes", "batteries".
        return word
            .strip_suffix('s')
            .filter(|w| !w.ends_with('s') && w.len() > 2)
            .and_then(|w| {
                known(w)
                    .or_else(|| known(w.strip_suffix('e')?))
                    .or_else(|| known(&format!("{}y", w.strip_suffix("ie")?)))
            });
    }
    if word.contains(' ') {
        return None;
    }
    WORDS
        .stems
        .iter()
        .find(|(stem, _)| word.starts_with(stem.as_str()))
        .map(|(_, glyph)| *glyph)
}

/// What was chosen by hand, on a product or a category. Either half may be left automatic.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct Chosen {
    pub icon: Option<Glyph>,
    pub colour: Option<Tint>,
}

/// How a product is shown, everywhere it is shown.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Look {
    pub icon: Glyph,
    pub colour: Tint,
    /// This till's photo of it, shown in place of the icon.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub photo: Option<Photo>,
}

/// Which photo: a new one of the same product has another time, so what was loaded can be kept
/// for as long as this stays the same.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Photo {
    pub product_id: ProductId,
    pub taken_at: i64,
}

impl Look {
    /// Picks the picture. `categories` is the product's category and its parents, nearest first.
    pub fn of(name: &str, kind: ProductType, chosen: Chosen, categories: &[(&str, Chosen)]) -> Look {
        let on_category = categories.iter().find_map(|(_, c)| c.icon);
        let icon = chosen
            .icon
            .or(on_category)
            .or_else(|| Glyph::of(name))
            .or_else(|| categories.iter().find_map(|(name, _)| Glyph::of(name)))
            .unwrap_or(match kind {
                ProductType::Service => Glyph::Service,
                ProductType::NonStock => Glyph::Grocery,
                ProductType::Stock => Glyph::Goods,
            });
        let colour = chosen
            .colour
            // Someone who picks an icon for one product expects that icon's own colour.
            .or_else(|| chosen.icon.map(Glyph::tint))
            .or_else(|| categories.iter().find_map(|(_, c)| c.colour))
            .unwrap_or_else(|| icon.tint());
        Look {
            icon,
            colour,
            photo: None,
        }
    }

    /// For a name alone: a sold line whose product is gone, or a new product being typed.
    pub fn from_name(name: &str) -> Look {
        Self::of(name, ProductType::Stock, Chosen::default(), &[])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn every_word_means_one_thing() {
        let mut seen: HashMap<String, Glyph> = HashMap::new();
        for &g in Glyph::ALL {
            for word in g.words().iter().flat_map(|w| w.split(',')) {
                let word = plain(word).split_whitespace().collect::<Vec<_>>().join(" ");
                assert!(!word.is_empty(), "{g:?} has an empty word");
                assert!(
                    word.split(' ').count() <= LONGEST,
                    "{word} is longer than a phrase can be"
                );
                if let Some(other) = seen.insert(word.clone(), g) {
                    panic!("{word:?} means both {other:?} and {g:?}");
                }
            }
        }
        let codes: HashSet<_> = Glyph::ALL.iter().map(|g| g.code()).collect();
        assert_eq!(codes.len(), Glyph::ALL.len());
    }

    #[test]
    fn a_name_is_recognised_in_three_languages() {
        for (name, icon) in [
            ("Fresh milk 1 l", Glyph::Milk),
            ("Milk powder 400 g", Glyph::Milk),
            ("Baby powder 200 g", Glyph::Beauty),
            ("කිරි පිටි 400g", Glyph::Milk),
            ("Milk chocolate", Glyph::Sweet),
            ("Chocolate milk", Glyph::Milk),
            ("Coconut oil 750 ml", Glyph::Oil),
            ("Ceylon black tea 200 g", Glyph::HotDrink),
            ("Eggs (10)", Glyph::Egg),
            ("Tomatoes 1kg", Glyph::Vegetable),
            ("AA BATTERIES x4", Glyph::Battery),
            ("Cotton T-shirt", Glyph::Clothes),
            ("Ginger beer 400 ml", Glyph::SoftDrink),
            ("Sardines in oil", Glyph::Fish),
            ("Biscuits with chocolate", Glyph::Biscuit),
            ("Refill for pens", Glyph::Pen),
            ("Dishwash liquid 500 ml", Glyph::Kitchen),
            ("Baby soap", Glyph::Soap),
            ("නැවුම් කිරි", Glyph::Milk),
            ("පොල් තෙල් 1L", Glyph::Oil),
            ("තේ කොළ 200g", Glyph::HotDrink),
            ("බිත්තර 10", Glyph::Egg),
            ("අයිස්ක්‍රීම්", Glyph::IceCream),
            ("අයිස්ක්රීම්", Glyph::IceCream),
            ("பால் 1L", Glyph::Milk),
            ("தேங்காய் எண்ணெய்", Glyph::Oil),
            ("முட்டைக்கோஸ்", Glyph::Greens),
            ("முட்டைகள்", Glyph::Egg),
            ("பிஸ்கட்டுகள்", Glyph::Biscuit),
        ] {
            assert_eq!(Glyph::of(name), Some(icon), "{name}");
        }
        for name in ["", "   ", "Zyx 400", "120", "(5)", "gas", "glass"] {
            assert!(
                Glyph::of(name).is_none() || name.contains("gas") || name.contains("glass"),
                "{name}"
            );
        }
        assert_eq!(Glyph::of("Zyx 400"), None);
    }

    #[test]
    fn the_nearest_choice_wins() {
        let none = Chosen::default();
        let pick = |icon, colour| Chosen { icon, colour };
        let of = |chosen, cats: &[(&str, Chosen)]| {
            let l = Look::of("Fresh milk", ProductType::Stock, chosen, cats);
            (l.icon, l.colour)
        };
        // Its own choice, then its category's, then the parent's, then its name.
        let own = pick(Some(Glyph::Gift), None);
        let cat = pick(Some(Glyph::Water), Some(Tint::Teal));
        let parent = pick(Some(Glyph::Grocery), Some(Tint::Green));
        assert_eq!(
            of(own, &[("Drinks", cat), ("Food", parent)]),
            (Glyph::Gift, Tint::Rose)
        );
        assert_eq!(
            of(none, &[("Drinks", cat), ("Food", parent)]),
            (Glyph::Water, Tint::Teal)
        );
        assert_eq!(
            of(none, &[("Drinks", none), ("Food", parent)]),
            (Glyph::Grocery, Tint::Green)
        );
        assert_eq!(of(none, &[("Drinks", none)]), (Glyph::Milk, Tint::Blue));
        // Only a colour: the picture still comes from the name.
        assert_eq!(
            of(pick(None, Some(Tint::Violet)), &[]),
            (Glyph::Milk, Tint::Violet)
        );
        assert_eq!(
            of(none, &[("Drinks", pick(None, Some(Tint::Clay)))]),
            (Glyph::Milk, Tint::Clay)
        );
        // A name that says nothing: the category's name, then the kind of product.
        let zyx = |kind, cats: &[(&str, Chosen)]| Look::of("Zyx", kind, none, cats).icon;
        assert_eq!(zyx(ProductType::Stock, &[("Stationery", none)]), Glyph::Pen);
        assert_eq!(zyx(ProductType::Stock, &[]), Glyph::Goods);
        assert_eq!(zyx(ProductType::NonStock, &[]), Glyph::Grocery);
        assert_eq!(zyx(ProductType::Service, &[]), Glyph::Service);
    }

    #[test]
    fn a_code_from_a_newer_till_reads_as_automatic() {
        #[derive(Deserialize)]
        struct P {
            #[serde(default, deserialize_with = "known")]
            icon: Option<Glyph>,
            #[serde(default, deserialize_with = "known")]
            colour: Option<Tint>,
        }
        let p: P = serde_json::from_str(r#"{"icon":"hologram","colour":"rose"}"#).unwrap();
        assert_eq!((p.icon, p.colour), (None, Some(Tint::Rose)));
        let p: P = serde_json::from_str("{}").unwrap();
        assert_eq!((p.icon, p.colour), (None, None));
        assert_eq!(serde_json::to_string(&Glyph::Milk).unwrap(), "\"milk\"");
    }

    #[test]
    fn the_picker_finds_icons_by_any_word() {
        let find = |typed: &str| {
            Glyph::ALL
                .iter()
                .copied()
                .filter(|g| g.answers(typed))
                .collect::<Vec<_>>()
        };
        assert_eq!(find("").len(), Glyph::ALL.len());
        assert_eq!(find("Yogh"), [Glyph::Milk]);
        assert_eq!(find("කෝපි"), [Glyph::HotDrink]);
        assert!(find("cream").contains(&Glyph::IceCream));
        assert_eq!(Glyph::Milk.name(Tongue::English), "Milk");
        assert_eq!(Glyph::Milk.name(Tongue::Tamil), "பால்");
    }
}
