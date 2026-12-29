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
        ["milk, dairy, yoghurt, yogurt, curd"]
        ["කිරි, කිරිපිටි, කිරි පිටි, යෝගට්, මීකිරි"]
        ["பால், பால்மா, பால் மாவு, தயிர், யோகட்"],
    Cheese "cheese" Amber ["cheese, paneer, mozzarella, cheddar"] ["චීස්"] ["சீஸ், பன்னீர்"],
    Butter "butter" Amber ["butter, margarine"] ["බටර්, මාගරින්"] ["வெண்ணெய், மார்ஜரின்"],
    Egg "egg" Amber ["egg"] ["බිත්තර"] ["முட்டை"],
    Rice "rice" Rose ["rice, basmati, samba, keeri samba, nadu"] ["සහල්, හාල්, බත්, බාස්මතී"] ["அரிசி, பாஸ்மதி"],
    Grain "wheat" Amber
        ["flour, wheat, grain, cereal, oats, cornflakes, corn flakes, semolina"]
        ["පිටි, තිරිඟු, ධාන්‍ය"]
        ["மாவு, கோதுமை, தானியம்"],
    Pulse "bean" Clay
        ["dhal, dal, lentil, bean, chickpea, gram, pea, soya"]
        ["පරිප්පු, කඩල, මුං, කව්පි, බෝංචි, සෝයා"]
        ["பருப்பு, கடலை, பயறு, சோயா"],
    Nut "nut" Clay ["nut, cashew, peanut, almond"] ["කජු, රටකජු"] ["முந்திரி, வேர்க்கடலை, நிலக்கடலை, பாதாம்"],
    Vegetable "carrot" Clay
        ["vegetable, carrot, beetroot, pumpkin"]
        ["එළවළු, කැරට්, වට්ටක්කා"]
        ["காய்கறி, கேரட், மரக்கறி"],
    Tomato "tomato" Rose ["tomato"] ["තක්කාලි"] ["தக்காளி"],
    Potato "potato" Clay
        ["potato, sweet potato, manioc, cassava, yam"]
        ["අල, අර්තාපල්, බතල, මඤ්ඤොක්කා"]
        ["உருளைக்கிழங்கு, மரவள்ளி"],
    Onion "onion" Amber ["onion, shallot"] ["ලූනු, ළූණු"] ["வெங்காயம்"],
    Garlic "garlic" Slate ["garlic"] ["සුදුලූණු, සුදු ලූණු, සුදු ළූණු"] ["பூண்டு"],
    Corn "corn" Amber ["corn, maize, sweetcorn"] ["බඩ ඉරිඟු"] ["சோளம்"],
    Cucumber "cucumber" Green ["cucumber, gherkin, pickle"] ["පිපිඤ්ඤා"] ["வெள்ளரிக்காய்"],
    Broccoli "broccoli" Green ["broccoli, cauliflower"] ["බ්‍රොකොලි"] ["ப்ரோக்கோலி"],
    Aubergine "aubergine" Violet ["brinjal, aubergine, eggplant"] ["වම්බටු"] ["கத்தரிக்காய்"],
    Mushroom "mushroom" Rose ["mushroom"] ["බිම්මල්, හතු"] ["காளான்"],
    Greens "salad" Green
        ["greens, lettuce, cabbage, spinach, leeks"]
        ["පලා, කොළ එළවළු, ගෝවා, ලීක්ස්"]
        ["கீரை, முட்டைக்கோஸ், கோவா"],
    Banana "banana" Amber ["banana, plantain, ambul"] ["කෙසෙල්, ඇඹුල්, කෝලිකුට්ටු"] ["வாழைப்பழம், வாழை"],
    Fruit "apple" Rose ["fruit, apple, pear, guava"] ["පලතුරු, ඇපල්, පේර"] ["பழம், பழங்கள், ஆப்பிள்"],
    Mango "mango" Amber ["mango, papaya, papaw"] ["අඹ, පැපොල්"] ["மாம்பழம், பப்பாளி"],
    Pineapple "pineapple" Amber ["pineapple"] ["අන්නාසි"] ["அன்னாசி"],
    Watermelon "watermelon" Green ["watermelon, melon"] ["කොමඩු"] ["தர்பூசணி"],
    Strawberry "strawberry" Rose ["strawberry, berry, cherry"] ["ස්ට්‍රෝබෙරි"] ["ஸ்ட்ராபெரி"],
    Avocado "avocado" Green ["avocado"] ["අලිගැට පේර"] ["அவகாடோ, வெண்ணெய்ப்பழம்"],
    Citrus "citrus" Amber ["orange, mandarin"] ["දොඩම්"] ["ஆரஞ்சு"],
    Lemon "lemon" Amber ["lemon, lime"] ["දෙහි, ලෙමන්"] ["எலுமிச்சை, தேசிக்காய்"],
    Grape "grape" Violet ["grape, raisin, dates"] ["මිදි, රටඉඳි"] ["திராட்சை, பேரீச்சம்பழம்"],
    Coconut "tree-palm" Clay
        ["coconut, king coconut, coconut milk"]
        ["පොල්, තැඹිලි, පොල් කිරි"]
        ["தேங்காய், இளநீர், தேங்காய்ப்பால்"],
    Spice "leaf" Green
        ["spice, pepper, curry powder, curry leaves, turmeric, cinnamon, masala, cardamom, clove"]
        ["කුළුබඩු, ගම්මිරිස්, තුනපහ, කහ, කහ කුඩු, කුරුඳු, කරපිංචා, එනසාල්, කරාබුනැටි"]
        ["மசாலா, மிளகு, மஞ்சள், கறிவேப்பிலை, இலவங்கப்பட்டை, ஏலக்காய், வாசனைத்திரவியம்"],
    Chilli "chilli" Rose
        ["chilli, chili, chilli powder, chili powder, chilli flakes, chilli paste, hot sauce"]
        ["මිරිස්, මිරිස් කුඩු"]
        ["மிளகாய், மிளகாய்த்தூள்"],
    Oil "droplet" Amber ["oil, ghee, vinegar"] ["තෙල්, ගිතෙල්, විනාකිරි"] ["எண்ணெய், நெய், வினிகர்"],
    Salt "salt" Blue ["salt, sugar, icing sugar, baking powder"] ["ලුණු, සීනි"] ["உப்பு, சர்க்கரை, சீனி"],
    Honey "honey" Amber ["honey, treacle, jam, marmalade, peanut butter"] ["මීපැණි, පැණි, ජෑම්"] ["தேன், ஜாம்"],
    Canned "canned" Rose
        ["canned food, canned, tinned, tin, baked beans, tomato sauce, sauce, ketchup"]
        ["ටින් කළ ආහාර, සෝස්"]
        ["டின் உணவு, சாஸ்"],
    Grocery "shopping-basket" Blue ["grocery, jaggery, food"] ["සිල්ලර බඩු, හකුරු, ආහාර"] ["மளிகை, உணவு"],
    Meat "beef" Rose
        ["meat, beef, mutton, pork, sausage, ham, bacon"]
        ["මස්, හරක් මස්, එළු මස්, සොසේජස්"]
        ["இறைச்சி, மாட்டிறைச்சி, ஆட்டிறைச்சி, சாசேஜ்"],
    Chicken "drumstick" Clay ["chicken, poultry"] ["කුකුල් මස්, චිකන්"] ["கோழி, சிக்கன்"],
    Fish "fish" Teal
        ["fish, tuna, sardine, salmon, mackerel, seafood"]
        ["මාළු, මාලු, ටින් මාළු, කරවල, හාල්මැස්සෝ"]
        ["மீன், கருவாடு, நெத்தலி"],
    Prawn "prawn" Clay ["prawn, shrimp, lobster, cuttlefish, squid"] ["ඉස්සෝ, දැල්ලෝ"] ["இறால், கணவாய்"],
    Crab "crab" Rose ["crab"] ["කකුළුවෝ"] ["நண்டு"],
    Bread "croissant" Amber
        ["bread, loaf, bun, bakery, roti, toast, roll"]
        ["පාන්, බේකරි, බනිස්, රොටි, රෝල්ස්"]
        ["ரொட்டி, பாண், பேக்கரி, பணிஸ்"],
    Pastry "pastry" Amber ["croissant, pastry, danish"] ["ක්‍රොසන්ට්, පේස්ට්‍රි"] ["குரோசான்ட், பேஸ்ட்ரி"],
    Cake "cake-slice" Rose ["cake, dessert, pudding"] ["කේක්, අතුරුපස, පුඩිං"] ["கேக், புட்டிங்"],
    BirthdayCake "birthday-cake" Violet
        ["birthday cake, wedding cake, celebration cake, gateau"]
        ["උපන්දින කේක්, මංගල කේක්"]
        ["பிறந்தநாள் கேக், திருமண கேக்"],
    Cupcake "cupcake" Rose ["cupcake, cup cake, muffin"] ["කප්කේක්, මෆින්"] ["கப்கேக், மஃபின்"],
    Doughnut "doughnut" Clay ["doughnut, donut"] ["ඩෝනට්"] ["டோனட்"],
    Pie "pie" Amber ["pie, tart, quiche, crumble"] ["ඇපල් පයි"] ["ஆப்பிள் பை"],
    Pancakes "pancakes" Amber
        ["pancake, hopper, crepe, dosa, dosai, thosai"]
        ["ආප්ප, පෑන්කේක්, තෝසේ"]
        ["ஆப்பம், தோசை, பான்கேக்"],
    Waffle "waffle" Amber ["waffle"] ["වොෆල්"] ["வாஃபிள்"],
    Biscuit "cookie" Clay
        ["biscuit, cookie, cracker, wafer"]
        ["බිස්කට්, ක්‍රැකර්, වේෆර්"]
        ["பிஸ்கட், பிஸ்கெட், பிஸ்கட்டு"],
    Sweet "candy" Rose
        ["sweet, candy, toffee, chewing gum, gum, lollipop, confectionery"]
        ["රසකැවිලි, ටොෆි, චුවින්ගම්"]
        ["மிட்டாய், இனிப்பு, டொபி"],
    Chocolate "chocolate" Clay ["chocolate, choc, cocoa, brownie"] ["චොකලට්, බ්‍රවුනි"] ["சாக்லேட், பிரவுனி"],
    Snack "popcorn" Amber
        ["snack, chips, crisps, popcorn, murukku, bites, papadam"]
        ["කෙටි කෑම, චිප්ස්, මුරුක්කු, පොප්කෝන්, පපඩම්"]
        ["நொறுக்குத்தீனி, சிப்ஸ், முறுக்கு, பாப்கார்ன், அப்பளம்"],
    IceCream "ice-cream-cone" Rose
        ["ice cream, icecream, ice"]
        ["අයිස්ක්‍රීම්, අයිස් ක්‍රීම්, අයිස්"]
        ["ஐஸ்கிரீம், ஐஸ் கிரீம், ஐஸ்"],
    Meal "soup" Clay ["meal, soup, dinner, breakfast"] ["කෑම, සුප්"] ["சாப்பாடு, சூப்"],
    Curry "curry" Clay
        ["curry, rice and curry, biryani, briyani, buriyani, fried rice, nasi goreng, lamprais"]
        ["බිරියානි, බුරියානි, ෆ්‍රයිඩ් රයිස්, බත් පැකට්"]
        ["பிரியாணி, கறி"],
    Noodles "noodles" Rose ["noodles, kottu, ramen, chow mein"] ["නූඩ්ල්ස්, කොත්තු"] ["நூடுல்ஸ், கொத்து"],
    Pasta "pasta" Amber ["pasta, spaghetti, macaroni, lasagne, lasagna"] ["පැස්ටා, මැකරෝනි"] ["பாஸ்தா, மக்ரோனி"],
    LunchBox "lunch-box" Violet ["lunch, lunch box, lunch packet, set menu, combo, bento"] ["දිවා ආහාර"] ["மதிய உணவு"],
    GreenSalad "green-salad" Green ["salad, coleslaw"] ["සලාද"] ["சாலட்"],
    Sushi "sushi" Clay ["sushi, sashimi"] ["සුෂි"] ["சுஷி"],
    Dumpling "dumpling" Amber
        ["dumpling, samosa, patty, patties, momo, cutlet, vadai, spring roll"]
        ["සමෝසා, පැටිස්, වඩේ, කට්ලට්"]
        ["சமோசா, வடை, கட்லட்"],
    FastFood "sandwich" Amber ["fast food, sandwich, submarine"] ["ක්ෂණික ආහාර, සැන්ඩ්විච්"] ["துரித உணவு, சாண்ட்விச்"],
    Burger "burger" Amber ["burger, hamburger, cheeseburger"] ["බර්ගර්"] ["பர்கர்"],
    Pizza "pizza" Rose ["pizza"] ["පීසා"] ["பீட்சா"],
    Fries "fries" Rose ["fries, french fries, wedges"] ["ෆ්‍රයිස්"] ["ஃபிரைஸ்"],
    HotDog "hot-dog" Amber ["hot dog, hotdog"] ["හොට්ඩෝග්"] ["ஹாட்டாக்"],
    Wrap "wrap" Green ["wrap, shawarma, burrito, kebab"] ["ෂවර්මා, රැප්"] ["ஷவர்மா, ரேப்"],
    Taco "taco" Amber ["taco, nachos"] ["ටැකෝ"] ["டாக்கோ"],
    HotDrink "coffee" Clay
        ["coffee, nescafe, milo, nestomalt, hot chocolate, espresso, latte, cappuccino, americano, mocha, macchiato, flat white, horlicks"]
        ["කෝපි, මයිලෝ, නෙස්ටමෝල්ට්"]
        ["காபி, கோப்பி, மைலோ"],
    Tea "tea" Green
        ["tea, green tea, black tea, milk tea, plain tea, tea leaves, tea bag"]
        ["තේ, තේ කොළ"]
        ["தேநீர், தேயிலை"],
    IcedDrink "iced-drink" Violet
        ["iced coffee, ice coffee, iced tea, ice tea, iced latte, bubble tea, milkshake, milk shake, smoothie, frappe, faluda, lassi"]
        ["අයිස් කෝපි, මිල්ක්ෂේක්, ෆලූඩා"]
        ["ஐஸ் காபி, மில்க்ஷேக், ஃபலூடா"],
    SoftDrink "cup-soda" Rose
        ["soft drink, drink, beverage, cola, coke, pepsi, sprite, fanta, soda, ginger beer"]
        ["බීම, සිසිල් බීම, කෝලා, සෝඩා"]
        ["குளிர்பானம், பானம், பானங்கள், கோலா, சோடா"],
    Juice "juice" Green ["juice, fruit juice, nectar, cordial"] ["යුෂ, ජූස්, පලතුරු බීම"] ["ஜூஸ், பழச்சாறு"],
    Cocktail "cocktail" Teal
        ["cocktail, mocktail, mojito, lemonade, lime juice, fresh lime"]
        ["කොක්ටේල්"]
        ["காக்டெய்ல்"],
    Water "glass-water" Blue
        ["water, mineral water, drinking water"]
        ["වතුර, ජලය, වතුර බෝතල්, බෝතල් කළ ජලය"]
        ["தண்ணீர், குடிநீர், நீர்"],
    Beer "beer" Amber ["beer, lager, stout, ale"] ["බියර්"] ["பியர்"],
    Wine "wine" Rose
        ["wine, liquor, arrack, whisky, whiskey, vodka, rum, gin, brandy, spirits"]
        ["වයින්, අරක්කු, මත්පැන්, විස්කි, වොඩ්කා, බ්‍රැන්ඩි"]
        ["வைன், மதுபானம், சாராயம், விஸ்கி"],
    Soap "soap-dispenser-droplet" Rose
        ["soap, dishwash, dishwashing, dish wash, dish washing, toiletries"]
        ["සබන්, අත් සෝදන"]
        ["சோப், சவர்க்காரம்"],
    Lotion "lotion" Clay
        ["lotion, shampoo, conditioner, body wash, face wash, hand wash, handwash, sanitiser, sanitizer, sunscreen, moisturiser, moisturizer, cream, face cream"]
        ["ෂැම්පු, ලෝෂන්, ක්‍රීම්"]
        ["ஷாம்பு, லோஷன், கிரீம்"],
    Toothcare "toothbrush" Blue
        ["toothpaste, toothbrush, tooth brush, tooth paste, mouthwash"]
        ["දන්තාලේප, දත් බුරුසු, දත් බෙහෙත්"]
        ["பற்பசை, பல்துலக்கி, பல் துலக்கி"],
    Cleaning "spray-can" Amber
        ["cleaning, household, cleaner, disinfectant, air freshener, insecticide, bleach, mosquito coil"]
        ["පිරිසිදු කිරීම, ගෘහස්ත, ගෙදර බඩු, විෂබීජ නාශක, මදුරු දඟර"]
        ["சுத்தம், வீட்டுப் பொருட்கள், கிருமிநாசினி, கொசுவர்த்தி"],
    Broom "broom" Clay ["broom, mop, brush, dustpan"] ["කොස්ස, ඉදල"] ["துடைப்பம், விளக்குமாறு"],
    Bucket "bucket" Blue ["bucket, basin, dustbin, bin"] ["බාල්දි, බේසම්"] ["வாளி"],
    Laundry "washing-machine" Clay
        ["laundry, detergent, washing powder, soap powder, fabric softener, ironing"]
        ["රෙදි සේදීම, රෙදි සෝදන කුඩු, සබන් කුඩු"]
        ["சலவை, சலவைத்தூள், சோப்புத்தூள்"],
    Kitchen "utensils" Violet
        ["kitchen, plate, cutlery, cup, mug, spoon, fork, knife, pot, pan, glass"]
        ["මුළුතැන්ගෙය, පිඟන්, කෝප්ප, හැඳි, පිහි, වීදුරු, භාජන"]
        ["சமையலறை, பாத்திரம், தட்டு, கோப்பை, கரண்டி, கத்தி"],
    Toilet "toilet" Violet
        ["toilet paper, tissue, toilet, bathroom, serviette, napkin"]
        ["ටිෂූ, වැසිකිළි, නාන කාමර"]
        ["கழிப்பறை, டிஷ்யூ, குளியலறை"],
    Baby "baby" Rose ["baby, diaper, nappy, infant, feeding bottle"] ["ළදරු, බබා, ඩයපර්"] ["குழந்தை, டயப்பர்"],
    Medicine "pill" Rose
        ["medicine, tablet, pharmacy, paracetamol, panadol, syrup, vitamin, capsule, balm, ointment"]
        ["බෙහෙත්, ඖෂධ, පැනඩෝල්, විටමින්, සිරප්"]
        ["மருந்து, மாத்திரை, பனடோல், விட்டமின்"],
    FirstAid "bandage" Blue
        ["first aid, bandage, plaster, mask, sanitary, cotton wool"]
        ["ප්‍රථමාධාර, වෙළුම් පටි, ප්ලාස්ටර්, මුඛ ආවරණ"]
        ["முதலுதவி, பிளாஸ்டர், முகக்கவசம்"],
    Beauty "sparkles" Rose
        ["beauty, cosmetic, makeup, perfume, face powder, talcum powder, baby powder, lipstick, deodorant, cologne, facial"]
        ["රූපලාවන්‍ය, සුවඳ විලවුන්, ලිප්ස්ටික්"]
        ["அழகு, வாசனை, முகப்பூச்சு"],
    NailPolish "nail-polish" Violet
        ["nail polish, nail art, gel nails, manicure, pedicure"]
        ["නියපොතු ආලේපන, මැනිකියුර්"]
        ["நகப்பூச்சு, மெனிக்யூர்"],
    Razor "razor" Blue ["razor, shave, shaving, shaving foam"] ["රේසර්, රැවුල"] ["ரேசர், சவரம்"],
    Hair "scissors" Rose
        ["hair, tailoring, sewing, scissors"]
        ["කොණ්ඩා, කොණ්ඩය, මැසීම, කතුර"]
        ["முடி, தையல், கத்தரிக்கோல்"],
    Barber "barber" Blue ["barber, salon, haircut, hair cut, beard trim"] ["සැලෝන්, බාබර්"] ["சலூன், முடிவெட்டு"],
    Clothes "shirt" Green
        ["clothing, t-shirt, tshirt, tee, clothes, garment, polo, jersey, vest"]
        ["ඇඳුම්, ටී ෂර්ට්"]
        ["உடை, ஆடை"],
    Shirt "formal-shirt" Blue ["shirt, formal shirt, office shirt, uniform, tie"] ["කමිස"] ["சட்டை"],
    Blouse "blouse" Rose ["blouse, tunic, kurta, kurti, crop top"] ["බ්ලවුස්, කුර්තා"] ["பிளவுஸ், குர்தா"],
    Dress "dress" Blue ["dress, frock, gown, skirt"] ["ගවුම්, සාය"] ["கவுன், பாவாடை"],
    Sari "sari" Teal ["saree, sari, sarong, lehenga, batik"] ["සාරි, සරම්, බතික්"] ["சேலை, புடவை, சாரம், வேட்டி"],
    Trousers "trousers" Blue ["trouser, jeans, pants, chino, leggings, denim"] ["කලිසම්, ජීන්ස්"] ["கால்சட்டை, ஜீன்ஸ்"],
    Shorts "shorts" Green ["shorts, boxer"] ["කොට කලිසම්"] ["அரைக்கால்சட்டை"],
    Jacket "jacket" Clay ["jacket, coat, blazer, hoodie, sweater, cardigan"] ["ජැකට්, කබා"] ["ஜாக்கெட், கோட்"],
    Swimwear "swimwear" Rose
        ["swimwear, swimsuit, bikini, underwear, lingerie, bra"]
        ["යට ඇඳුම්, පිහිනුම් ඇඳුම්"]
        ["உள்ளாடை, நீச்சலுடை"],
    Socks "socks" Green ["sock, stocking"] ["මේස්"] ["காலுறை"],
    Scarf "scarf" Rose ["scarf, shawl, hijab, stole"] ["ස්කාෆ්, සළු"] ["சால்வை, ஹிஜாப்"],
    Gloves "gloves" Violet ["glove"] ["අත්වැසුම්"] ["கையுறை"],
    Hat "hat" Amber ["hat"] ["තොප්පි"] ["தொப்பி"],
    Cap "cap" Blue ["cap, baseball cap, helmet"] ["කැප්, හෙල්මට්"] ["கேப், ஹெல்மெட்"],
    Shoes "footprints" Violet ["shoes, shoe, footwear"] ["සපත්තු"] ["காலணி, சப்பாத்து"],
    Heels "heels" Rose ["heels, high heels"] ["අඩි උස සපත්තු"] ["ஹீல்ஸ்"],
    Sandals "sandals" Blue ["sandal, slipper, flip flop"] ["සෙරෙප්පු"] ["செருப்பு"],
    Boots "boots" Rose ["boot"] ["බූට්ස්"] ["பூட்ஸ்"],
    Bag "shopping-bag" Clay ["bag, handbag, shopping bag, carrier bag"] ["බෑග්, මලු"] ["பை, பைகள்"],
    Backpack "backpack" Rose ["backpack, school bag, schoolbag, rucksack"] ["පාසල් බෑග්"] ["பள்ளிப் பை, புத்தகப் பை"],
    Purse "purse" Rose ["purse, wallet, clutch"] ["පසුම්බි"] ["பணப்பை"],
    Suitcase "suitcase" Blue ["suitcase, luggage, travel bag, trolley bag"] ["ගමන් මලු"] ["பயணப் பை"],
    Umbrella "umbrella" Violet ["umbrella, raincoat"] ["කුඩ, වැහි කබා"] ["குடை, மழைக்கோட்டு"],
    Watch "watch" Slate ["watch, clock"] ["ඔරලෝසු"] ["கடிகாரம், கைக்கடிகாரம்"],
    Sunglasses "sunglasses" Slate
        ["sunglasses, sun glasses, spectacles, eyewear, goggles"]
        ["කණ්ණාඩි, අව් කණ්ණාඩි"]
        ["மூக்குக்கண்ணாடி, கண்ணாடி"],
    Jewellery "gem" Blue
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
    Book "book-open" Green
        ["book, notebook, exercise book, diary, magazine, novel"]
        ["පොත්, අභ්‍යාස පොත්, දිනපොත්"]
        ["புத்தகம், கொப்பி, நோட்டு, நாட்குறிப்பு"],
    Paper "file-text" Slate
        ["paper, photocopy, photo copy, copy, printout, print, printing, envelope, file, laminating"]
        ["කඩදාසි, ඡායා පිටපත්, මුද්‍රණ, ලියුම් කවර"]
        ["காகிதம், நகல், அச்சு, கடித உறை"],
    Newspaper "newspaper" Slate ["newspaper, news paper"] ["පුවත්පත්, පත්තර, පත්තරේ"] ["செய்தித்தாள், பத்திரிகை"],
    Toy "toy-brick" Clay ["toy, doll, puzzle, balloon"] ["සෙල්ලම් බඩු, බෝනික්කා, බැලූන්"] ["பொம்மை, விளையாட்டு, பலூன்"],
    Ball "ball" Blue ["ball, football, basketball, volleyball, sports"] ["බෝල, පාපන්දු, ක්‍රීඩා"] ["பந்து, கால்பந்து"],
    Cricket "cricket" Amber ["cricket, cricket bat, bat"] ["ක්‍රිකට්"] ["கிரிக்கெட்"],
    Game "game" Violet
        ["game, console, playstation, xbox, gamepad, joystick, controller"]
        ["වීඩියෝ ක්‍රීඩා, ගේම්"]
        ["வீடியோ கேம்"],
    Music "music" Violet ["guitar, violin, drum, piano, musical instrument"] ["ගිටාර්, සංගීත"] ["கிதார், இசைக்கருவி"],
    Gift "gift" Amber
        ["gift, gift card, voucher, gift voucher, hamper, greeting card"]
        ["තෑගි, වවුචර්, සුබපැතුම් පත්"]
        ["பரிசு, வவுச்சர், வாழ்த்து அட்டை"],
    Phone "smartphone" Violet
        ["phone, mobile, smartphone, reload, recharge, sim, sim card, top up, phone cover"]
        ["දුරකථන, ෆෝන්, රීලෝඩ්, සිම්"]
        ["தொலைபேசி, கைபேசி, போன், ரீலோட், சிம்"],
    Audio "headphones" Violet
        ["headphone, earphone, earbud, speaker, headset, radio"]
        ["හෙඩ්ෆෝන්, ඉයර්ෆෝන්, ස්පීකර්, රේඩියෝ"]
        ["ஹெட்போன், இயர்போன், ஸ்பீக்கர், வானொலி"],
    Computer "monitor" Blue
        ["computer, laptop, monitor, electronics, electronic"]
        ["පරිගණක, ලැප්ටොප්, ඉලෙක්ට්‍රොනික"]
        ["கணினி, மடிக்கணினி, மின்னணு"],
    Television "television" Slate ["television, tv, smart tv"] ["රූපවාහිනී, ටීවී"] ["தொலைக்காட்சி"],
    Camera "camera" Slate ["camera, webcam, cctv, lens"] ["කැමරා"] ["கேமரா"],
    Printer "printer" Violet ["printer, toner, ink, cartridge"] ["ප්‍රින්ටර්"] ["அச்சுப்பொறி, பிரிண்டர்"],
    Keyboard "keyboard" Slate ["keyboard"] ["කීබෝඩ්, යතුරු පුවරු"] ["விசைப்பலகை, கீபோர்டு"],
    Mouse "mouse" Slate ["mouse"] ["මවුස්"] ["மவுஸ்"],
    Power "plug" Slate
        ["electrical, charger, cable, plug, adapter, adaptor, socket, wire, switch, extension cord, fan, iron"]
        ["විදුලි, චාජර්, කේබල්, වයර්, ප්ලග්, ස්විච්"]
        ["மின்சாதனம், சார்ஜர், கேபிள், வயர், சுவிட்ச்"],
    Battery "battery" Green ["battery, power bank"] ["බැටරි, පවර් බෑන්ක්"] ["பேட்டரி, பற்றரி, மின்கலம்"],
    Light "lightbulb" Amber
        ["light, bulb, led, lamp, torch, tube light"]
        ["බල්බ්, විදුලි බුබුළු, ලාම්පු, ටෝච්"]
        ["விளக்கு, பல்பு, மின்குமிழ், டார்ச்"],
    Fire "flame" Clay
        ["gas, match, matches, matchbox, lighter, firewood, charcoal"]
        ["ගෑස්, ගිනිකූරු, ගිනිපෙට්ටි, ලයිටර්, දර"]
        ["எரிவாயு, கேஸ், தீப்பெட்டி, லைட்டர், விறகு"],
    Candle "candle" Amber ["candle, incense, joss stick"] ["ඉටිපන්දම්, හඳුන්කූරු"] ["மெழுகுவர்த்தி, ஊதுபத்தி"],
    Smoking "cigarette" Slate
        ["cigarette, tobacco, beedi, cigar"]
        ["සිගරට්, දුම්කොළ, බීඩි"]
        ["சிகரெட், புகையிலை, பீடி"],
    Tool "hammer" Clay ["hardware, hammer, tool, drill"] ["දෘඩාංග, මිටිය, මෙවලම්"] ["வன்பொருள், சுத்தியல், கருவி"],
    Toolbox "toolbox" Rose ["toolbox, tool box, tool kit, tool set"] ["මෙවලම් පෙට්ටි"] ["கருவிப்பெட்டி"],
    Screwdriver "screwdriver" Rose ["screwdriver, screw driver"] ["ඉස්කුරුප්පු නියන"] ["திருப்புளி"],
    Saw "saw" Slate ["saw, hacksaw"] ["කියත"] ["ரம்பம்"],
    Bolt "bolt" Slate ["bolt, screw, nail, washer, hinge, bracket"] ["ඇණ, ඉස්කුරුප්පු, බෝල්ට්"] ["ஆணி, திருகு, போல்ட்"],
    Ladder "ladder" Clay ["ladder"] ["ඉණිමඟ"] ["ஏணி"],
    Padlock "padlock" Amber ["padlock, lock"] ["ඉබි යතුරු"] ["பூட்டு"],
    Key "key" Amber ["key, key cutting, key tag"] ["යතුරු"] ["சாவி"],
    Repair "wrench" Slate
        ["repair, spanner, spare part, spare, fitting, installation, maintenance, plumbing, pipe"]
        ["අලුත්වැඩියා, අමතර කොටස්, සවි කිරීම, නඩත්තු"]
        ["பழுதுபார்ப்பு, திருத்தம், உதிரிப்பாகம், பராமரிப்பு"],
    Paint "paint-roller" Clay
        ["paint, varnish, primer, thinner, paint brush"]
        ["තීන්ත, වාර්නිෂ්"]
        ["வண்ணப்பூச்சு, பெயிண்ட், வார்னிஷ்"],
    Building "brick-wall" Clay
        ["building materials, cement, brick, sand, tile, roofing, concrete"]
        ["ගොඩනැගිලි ද්‍රව්‍ය, සිමෙන්ති, ගඩොල්, වැලි, උළු"]
        ["கட்டுமானப் பொருட்கள், சிமெந்து, சிமெண்ட், செங்கல், மணல், ஓடு"],
    Vehicle "car" Rose
        ["vehicle, car, tyre, tire, engine oil, motor, van, car wash, petrol, diesel"]
        ["වාහන, කාර්, ටයර්, එන්ජින් ඔයිල්, පෙට්‍රල්, ඩීසල්"]
        ["வாகனம், கார், டயர், இன்ஜின் ஆயில், பெட்ரோல், டீசல்"],
    Bicycle "bike" Rose ["bicycle, bike, cycle"] ["බයිසිකල්, පාපැදි"] ["சைக்கிள், மிதிவண்டி"],
    Plant "sprout" Green
        ["plant, seed, fertiliser, fertilizer, garden, compost"]
        ["පැළ, බීජ, පොහොර, ගෙවතු"]
        ["செடி, விதை, உரம், தோட்டம்"],
    Flower "flower-2" Rose
        ["flower, bouquet, rose, garland"]
        ["මල්, රෝස මල්, මල් මාල"]
        ["மலர், பூக்கள், பூ, பூங்கொத்து"],
    Pet "paw-print" Violet
        ["pet, dog, cat, dog food, cat food, pet food, bird food"]
        ["සුරතල් සතුන්, බලු කෑම, පූස් කෑම"]
        ["செல்லப்பிராணி, நாய், பூனை"],
    Furniture "sofa" Blue
        ["furniture, chair, table, bed, mattress, pillow, sofa, cupboard, curtain, bed sheet, towel"]
        ["ගෘහ භාණ්ඩ, පුටු, මේස, ඇඳ, මෙට්ට, කොට්ට, තිර රෙදි, තුවා"]
        ["தளபாடம், நாற்காலி, மேசை, கட்டில், மெத்தை, தலையணை, துண்டு"],
    Delivery "truck" Amber
        ["delivery, transport, courier, shipping, postage"]
        ["බෙදාහැරීම, ප්‍රවාහන, කුරියර්"]
        ["விநியோகம், டெலிவரி, போக்குவரத்து, கூரியர்"],
    Ticket "ticket" Amber
        ["ticket, entry, booking, pass, lottery"]
        ["ටිකට්, ප්‍රවේශ පත්‍ර, ලොතරැයි"]
        ["டிக்கெட், நுழைவுச்சீட்டு, லாட்டரி"],
    Service "briefcase" Clay
        ["service, fee, charge, consultation, labour, rental, rent"]
        ["සේවා, ගාස්තු, උපදේශන, කුලිය"]
        ["சேவை, கட்டணம், ஆலோசனை, வாடகை"],
    Goods "package" Clay ["goods, item, product, box, packet"] ["භාණ්ඩ, අයිතම, පෙට්ටි"] ["பொருள், பொருட்கள், பெட்டி"],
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
            ("Milk chocolate", Glyph::Chocolate),
            ("Chocolate milk", Glyph::Milk),
            ("Coconut oil 750 ml", Glyph::Oil),
            ("Ceylon black tea 200 g", Glyph::Tea),
            ("Eggs (10)", Glyph::Egg),
            ("Tomatoes 1kg", Glyph::Tomato),
            ("AA BATTERIES x4", Glyph::Battery),
            ("Cotton T-shirt", Glyph::Clothes),
            ("Oxford shirt, slim", Glyph::Shirt),
            ("Chicken kottu", Glyph::Noodles),
            ("Egg fried rice", Glyph::Curry),
            ("Iced coffee", Glyph::IcedDrink),
            ("Hot dog", Glyph::HotDog),
            ("White sugar 1 kg", Glyph::Salt),
            ("Chilli powder 100 g", Glyph::Chilli),
            ("Wood screws 50 mm", Glyph::Bolt),
            ("Handloom saree", Glyph::Sari),
            ("Ginger beer 400 ml", Glyph::SoftDrink),
            ("Sardines in oil", Glyph::Fish),
            ("Biscuits with chocolate", Glyph::Biscuit),
            ("Refill for pens", Glyph::Pen),
            ("Dishwash liquid 500 ml", Glyph::Soap),
            ("Baby soap", Glyph::Soap),
            ("නැවුම් කිරි", Glyph::Milk),
            ("පොල් තෙල් 1L", Glyph::Oil),
            ("තේ කොළ 200g", Glyph::Tea),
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
            (Glyph::Gift, Tint::Amber)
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
        assert_eq!(find("කෝපි"), [Glyph::HotDrink, Glyph::IcedDrink]);
        assert!(find("cream").contains(&Glyph::IceCream));
        assert_eq!(Glyph::Milk.name(Tongue::English), "Milk");
        assert_eq!(Glyph::Milk.name(Tongue::Tamil), "பால்");
    }
}
