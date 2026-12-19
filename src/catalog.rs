use crate::models::GameRule;
use std::collections::BTreeMap;

fn slugify(name: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            dash = false;
        } else if !dash && !out.is_empty() {
            out.push('-');
            dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "uncategorized".into()
    } else {
        out
    }
}

fn rule(name: &str, genre: &str, exe: &str, accent: &str) -> GameRule {
    GameRule {
        name: name.into(),
        exe: exe.to_ascii_lowercase(),
        genre: genre.into(),
        slug: slugify(name),
        accent: accent.into(),
    }
}

pub fn default_rules() -> Vec<GameRule> {
    vec![
        rule("Valorant", "Tactical shooter", "valorant.exe", "#ff5468"),
        rule("Counter-Strike 2", "Tactical shooter", "cs2.exe", "#f5a623"),
        rule(
            "Counter-Strike: Global Offensive",
            "Tactical shooter",
            "csgo.exe",
            "#f5a623",
        ),
        rule(
            "Counter-Strike 1.6",
            "Tactical shooter",
            "hl.exe",
            "#f5a623",
        ),
        rule(
            "Fortnite",
            "Battle royale",
            "fortniteclient-win64-shipping.exe",
            "#7f6bff",
        ),
        rule("Apex Legends", "Battle royale", "r5apex.exe", "#ff4c5b"),
        rule(
            "PUBG: Battlegrounds",
            "Battle royale",
            "tslgame.exe",
            "#f3b33d",
        ),
        rule("Call of Duty", "FPS", "cod.exe", "#7ed957"),
        rule(
            "Call of Duty: Modern Warfare",
            "FPS",
            "modernwarfare.exe",
            "#7ed957",
        ),
        rule(
            "Call of Duty: Warzone",
            "Battle royale",
            "modernwarfare.exe",
            "#7ed957",
        ),
        rule("Warzone", "Battle royale", "cod.exe", "#7ed957"),
        rule("Overwatch 2", "Hero shooter", "overwatch.exe", "#f99e1a"),
        rule(
            "League of Legends",
            "MOBA",
            "league of legends.exe",
            "#1db4ff",
        ),
        rule("Dota 2", "MOBA", "dota2.exe", "#ff5a4c"),
        rule("Minecraft", "Sandbox", "javaw.exe", "#70d65b"),
        rule("Minecraft: Java Edition", "Sandbox", "javaw.exe", "#70d65b"),
        rule(
            "Minecraft for Windows",
            "Sandbox",
            "minecraft.windows.exe",
            "#70d65b",
        ),
        rule("Roblox", "Sandbox", "robloxplayerbeta.exe", "#e84b5f"),
        rule("Grand Theft Auto V", "Open world", "gta5.exe", "#f4b84a"),
        rule(
            "Grand Theft Auto V (Enhanced)",
            "Open world",
            "gta5_enhanced.exe",
            "#f4b84a",
        ),
        rule("Red Dead Redemption 2", "Open world", "rdr2.exe", "#b94848"),
        rule("Forza Horizon 5", "Racing", "forzahorizon5.exe", "#ff6f3f"),
        rule("Forza Horizon 4", "Racing", "forzahorizon4.exe", "#ff6f3f"),
        rule("Rocket League", "Sports", "rocketleague.exe", "#0097ff"),
        rule("EA Sports FC 25", "Sports", "fc25.exe", "#66df89"),
        rule("FIFA 23", "Sports", "fifa23.exe", "#66df89"),
        rule(
            "Rainbow Six Siege",
            "Tactical shooter",
            "rainbowsix.exe",
            "#4dc2ff",
        ),
        rule(
            "Tom Clancy's Rainbow Six Siege",
            "Tactical shooter",
            "rainbowsix_dx11.exe",
            "#4dc2ff",
        ),
        rule(
            "Escape from Tarkov",
            "Extraction shooter",
            "escapefromtarkov.exe",
            "#b9a575",
        ),
        rule("Rust", "Survival", "rustclient.exe", "#cf5e32"),
        rule(
            "ARK: Survival Evolved",
            "Survival",
            "shootergame.exe",
            "#65c09c",
        ),
        rule("Destiny 2", "FPS", "destiny2.exe", "#f6f0d0"),
        rule("Warframe", "Action RPG", "warframe.x64.exe", "#6bd0ff"),
        rule(
            "The Witcher 3: Wild Hunt",
            "Action RPG",
            "witcher3.exe",
            "#c64c4c",
        ),
        rule(
            "Cyberpunk 2077",
            "Action RPG",
            "cyberpunk2077.exe",
            "#f0dd24",
        ),
        rule("Elden Ring", "Action RPG", "eldenring.exe", "#d5b95f"),
        rule("Baldur's Gate 3", "RPG", "bg3.exe", "#b37a54"),
        rule("Baldur's Gate 3 (DX11)", "RPG", "bg3_dx11.exe", "#b37a54"),
        rule("Starfield", "Action RPG", "starfield.exe", "#6d9dff"),
        rule(
            "Hogwarts Legacy",
            "Action RPG",
            "hogwartslegacy.exe",
            "#c6a15b",
        ),
        rule(
            "Palworld",
            "Survival",
            "palworld-win64-shipping.exe",
            "#60d2ff",
        ),
        rule(
            "Helldivers 2",
            "Co-op shooter",
            "helldivers2.exe",
            "#ffd541",
        ),
        rule(
            "Dead by Daylight",
            "Horror",
            "deadbydaylight-win64-shipping.exe",
            "#ea4b51",
        ),
        rule("Phasmophobia", "Horror", "phasmophobia.exe", "#8b8cff"),
        rule("Lethal Company", "Horror", "lethal company.exe", "#e64b4b"),
        rule("Sea of Thieves", "Adventure", "sotgame.exe", "#67c5cb"),
        rule("No Man's Sky", "Adventure", "nms.exe", "#ed6262"),
        rule("Terraria", "Sandbox", "terraria.exe", "#67b856"),
        rule(
            "Stardew Valley",
            "Simulation",
            "stardew valley.exe",
            "#f3b652",
        ),
        rule("Team Fortress 2", "FPS", "hl2.exe", "#e99657"),
        rule(
            "Left 4 Dead 2",
            "Co-op shooter",
            "left4dead2.exe",
            "#cd5757",
        ),
        rule("Garry's Mod", "Sandbox", "gmod.exe", "#80a9d8"),
        rule("Portal 2", "Puzzle", "portal2.exe", "#66b4db"),
        rule("Half-Life: Alyx", "VR", "hlvr.exe", "#ff8d34"),
        rule("Among Us", "Social deduction", "among us.exe", "#f44336"),
        rule("Fall Guys", "Party", "fallguys_client.exe", "#ff7eb7"),
        rule("The Sims 4", "Simulation", "ts4_x64.exe", "#54c5a7"),
        rule(
            "Microsoft Flight Simulator",
            "Simulation",
            "flightsimulator.exe",
            "#45a2ef",
        ),
        rule("X-Plane 12", "Simulation", "x-plane.exe", "#6caff5"),
        rule("eFootball", "Sports", "efootball.exe", "#2683e8"),
        rule(
            "Street Fighter 6",
            "Fighting",
            "streetfighter6.exe",
            "#f06d3e",
        ),
        rule("Tekken 8", "Fighting", "tekken8.exe", "#8e7bff"),
        rule("Mortal Kombat 1", "Fighting", "mk12.exe", "#d8b04c"),
        rule(
            "Guilty Gear -Strive-",
            "Fighting",
            "ggst-win64-shipping.exe",
            "#ed6478",
        ),
        rule("Assetto Corsa", "Racing", "acs.exe", "#ef5b5b"),
        rule("Assetto Corsa Competizione", "Racing", "acc.exe", "#ef5b5b"),
        rule("iRacing", "Racing", "iracingsim64dx11.exe", "#f6b53d"),
        rule("BeamNG.drive", "Racing", "beamng.drive.x64.exe", "#ff9f43"),
        rule("Trackmania", "Racing", "trackmaniastadium.exe", "#40b5ff"),
        rule("Factorio", "Simulation", "factorio.exe", "#f39b43"),
        rule(
            "Cities: Skylines II",
            "Simulation",
            "cities2.exe",
            "#4aa6db",
        ),
        rule(
            "Euro Truck Simulator 2",
            "Simulation",
            "eurotrucks2.exe",
            "#4c9bd5",
        ),
        rule(
            "American Truck Simulator",
            "Simulation",
            "amtrucks.exe",
            "#4c9bd5",
        ),
        rule(
            "Satisfactory",
            "Simulation",
            "factorygame-win64-shipping.exe",
            "#f4a64c",
        ),
        rule(
            "Hollow Knight",
            "Metroidvania",
            "hollow_knight.exe",
            "#7ebcd0",
        ),
        rule("Hades", "Roguelike", "hades.exe", "#e45842"),
        rule("Hades II", "Roguelike", "hades2.exe", "#c45dff"),
        rule("Risk of Rain 2", "Roguelike", "riskofrain2.exe", "#e6b64d"),
        rule("Slay the Spire", "Roguelike", "java.exe", "#b9785c"),
        rule("Dead Cells", "Roguelike", "deadcells.exe", "#db4c5d"),
        rule("Celeste", "Platformer", "celeste.exe", "#d6698e"),
        rule("Cuphead", "Platformer", "cuphead.exe", "#e54b4b"),
        rule("It Takes Two", "Co-op", "it takes two.exe", "#68b8d0"),
        rule("Overcooked! 2", "Co-op", "overcooked2.exe", "#f0a23c"),
        rule("Brawlhalla", "Fighting", "brawlhalla.exe", "#f2b641"),
        rule("MultiVersus", "Fighting", "multiversus.exe", "#a266ff"),
        rule(
            "Marvel Rivals",
            "Hero shooter",
            "marvelrivals.exe",
            "#f95a58",
        ),
        rule("The Finals", "FPS", "discovery.exe", "#f4c851"),
        rule(
            "Hunt: Showdown",
            "Extraction shooter",
            "huntgame.exe",
            "#a28d70",
        ),
        rule(
            "Delta Force",
            "FPS",
            "deltaforceclient-win64-shipping.exe",
            "#56c98a",
        ),
        rule("Battlefield 2042", "FPS", "bf2042.exe", "#4cc7f5"),
        rule("Battlefield V", "FPS", "bfv.exe", "#4cc7f5"),
        rule("Battlefield 1", "FPS", "bf1.exe", "#4cc7f5"),
        rule("Doom Eternal", "FPS", "doometernalx64vk.exe", "#e5683b"),
        rule("Halo Infinite", "FPS", "haloinfinite.exe", "#65c6a4"),
        rule(
            "Halo: The Master Chief Collection",
            "FPS",
            "mccwin64-shipping.exe",
            "#65c6a4",
        ),
        rule("Titanfall 2", "FPS", "titanfall2.exe", "#4e9ad7"),
        rule("Borderlands 3", "FPS", "borderlands3.exe", "#f0bb48"),
        rule(
            "BioShock Infinite",
            "FPS",
            "bioshockinfinite.exe",
            "#8cd2d3",
        ),
        rule(
            "Star Wars Jedi: Survivor",
            "Action",
            "jedisurvivor.exe",
            "#62b7ff",
        ),
        rule(
            "Star Wars Battlefront II",
            "FPS",
            "starwarsbattlefrontii.exe",
            "#d9b75e",
        ),
        rule("God of War", "Action", "gow.exe", "#bf4b47"),
        rule("God of War Ragnarök", "Action", "gowr.exe", "#bf4b47"),
        rule(
            "Ghost of Tsushima",
            "Action",
            "ghost-win64-shipping.exe",
            "#d66a6b",
        ),
        rule(
            "Spider-Man Remastered",
            "Action",
            "spiderman.exe",
            "#e34b52",
        ),
        rule(
            "Marvel's Spider-Man 2",
            "Action",
            "spiderman2.exe",
            "#e34b52",
        ),
        rule(
            "Horizon Zero Dawn",
            "Action",
            "horizonzerodawn.exe",
            "#f1a551",
        ),
        rule(
            "Horizon Forbidden West",
            "Action",
            "horizonforbiddenwest.exe",
            "#f1a551",
        ),
        rule("The Last of Us Part I", "Action", "tlou-i.exe", "#b8a56a"),
        rule("Death Stranding", "Adventure", "ds.exe", "#9bc2d5"),
        rule("Death Stranding 2", "Adventure", "ds2.exe", "#9bc2d5"),
        rule("Control", "Action", "control_dx12.exe", "#e84b58"),
        rule("Alan Wake 2", "Horror", "alanwake2.exe", "#c34646"),
        rule("Resident Evil 4", "Horror", "bio4.exe", "#db4b4b"),
        rule("Resident Evil Village", "Horror", "re8.exe", "#db4b4b"),
        rule(
            "Monster Hunter Wilds",
            "Action RPG",
            "monsterhunterwilds.exe",
            "#d6aa59",
        ),
        rule(
            "Monster Hunter: World",
            "Action RPG",
            "monsterhunterworld.exe",
            "#d6aa59",
        ),
        rule("Dragon's Dogma 2", "Action RPG", "dd2.exe", "#d5b76c"),
        rule(
            "Final Fantasy VII Remake",
            "RPG",
            "ff7remake.exe",
            "#75bbdc",
        ),
        rule("Final Fantasy XIV", "MMORPG", "ffxiv_dx11.exe", "#7b83dc"),
        rule("Final Fantasy XVI", "Action RPG", "ffxvi.exe", "#c7626c"),
        rule("World of Warcraft", "MMORPG", "wow.exe", "#f2bf4a"),
        rule("Old School RuneScape", "MMORPG", "osrs.exe", "#d4b26b"),
        rule("Path of Exile", "Action RPG", "pathofexile.exe", "#a78b62"),
        rule(
            "Path of Exile 2",
            "Action RPG",
            "pathofexilesteam.exe",
            "#a78b62",
        ),
        rule("Diablo IV", "Action RPG", "diablo iv.exe", "#dc4f4f"),
        rule("Lost Ark", "MMORPG", "lostark.exe", "#d9a54b"),
        rule("New World", "MMORPG", "newworld.exe", "#d48f4e"),
        rule(
            "Apex Legends (DX12)",
            "Battle royale",
            "r5apex_dx12.exe",
            "#ff4c5b",
        ),
        rule("Squad", "FPS", "squadgame.exe", "#a6b06e"),
        rule("Arma 3", "FPS", "arma3_x64.exe", "#a6b06e"),
        rule("DayZ", "Survival", "dayz_x64.exe", "#95a65e"),
        rule(
            "Project Zomboid",
            "Survival",
            "projectzomboid64.exe",
            "#c96d5d",
        ),
        rule("Valheim", "Survival", "valheim.exe", "#b3554b"),
        rule("The Forest", "Survival", "theforest.exe", "#87a36b"),
        rule(
            "Sons of the Forest",
            "Survival",
            "sonsoftheforest.exe",
            "#87a36b",
        ),
        rule("Subnautica", "Survival", "subnautica.exe", "#47b5d1"),
        rule("VRChat", "Social", "vrchat.exe", "#69b5ff"),
        rule("Geometry Dash", "Platformer", "geometrydash.exe", "#67c6ff"),
        rule("FiveM", "Open world", "fivem.exe", "#f1a543"),
        rule(
            "Farming Simulator 25",
            "Simulation",
            "farmingSimulator2025.exe",
            "#71b95f",
        ),
        rule(
            "Microsoft Solitaire Collection",
            "Casual",
            "solitaire.exe",
            "#53b48a",
        ),
    ]
}

pub fn rule_map() -> BTreeMap<String, GameRule> {
    let mut map = BTreeMap::new();
    for r in default_rules() {
        map.insert(r.exe.clone(), r);
    }
    map
}

pub fn is_known_game(directory: &str, exe: &str) -> bool {
    let dir = directory.to_ascii_lowercase();
    let exe = exe.to_ascii_lowercase();
    let dir_hits = [
        "steamapps",
        "epic games",
        "riot games",
        "blizzard",
        "battle.net",
        "ubisoft",
        "electronic arts",
        "ea games",
        "xboxgames",
        "gog games",
        "gog galaxy",
        "itch",
        "rockstar games",
        "amazon games",
        "humble bundle",
        "paradox interactive",
    ];
    if dir_hits.iter().any(|k| dir.contains(k)) {
        return true;
    }
    let exact = [
        "minecraft.windows.exe",
        "minecraftlauncher.exe",
        "javaw.exe",
        "valorant.exe",
        "cs2.exe",
        "fortniteclient-win64-shipping.exe",
        "league of legends.exe",
        "dota2.exe",
        "gta5.exe",
        "r5apex.exe",
        "overwatch.exe",
        "gta5_enhanced.exe",
        "robloxplayerbeta.exe",
        "rustclient.exe",
        "bg3.exe",
        "eldenring.exe",
        "cyberpunk2077.exe",
        "witcher3.exe",
        "terraria.exe",
        "starfield.exe",
        "forzahorizon5.exe",
        "rocketleague.exe",
        "tslgame.exe",
        "escapefromtarkov.exe",
    ];
    exact.contains(&exe.as_str())
}

pub fn guess_game_from_title(title: &str) -> Option<GameRule> {
    let low = title.to_ascii_lowercase();
    let checks: &[(&str, &str, &str, &str)] = &[
        ("valorant", "Valorant", "Tactical shooter", "#ff5468"),
        (
            "counter-strike",
            "Counter-Strike 2",
            "Tactical shooter",
            "#f5a623",
        ),
        ("fortnite", "Fortnite", "Battle royale", "#7f6bff"),
        ("minecraft", "Minecraft", "Sandbox", "#70d65b"),
        ("league of legends", "League of Legends", "MOBA", "#1db4ff"),
        ("roblox", "Roblox", "Sandbox", "#e84b5f"),
        (
            "grand theft auto",
            "Grand Theft Auto V",
            "Open world",
            "#f4b84a",
        ),
        ("apex legends", "Apex Legends", "Battle royale", "#ff4c5b"),
        ("overwatch", "Overwatch 2", "Hero shooter", "#f99e1a"),
        ("cyberpunk", "Cyberpunk 2077", "Action RPG", "#f0dd24"),
        ("elden ring", "Elden Ring", "Action RPG", "#d5b95f"),
        ("rocket league", "Rocket League", "Sports", "#0097ff"),
        ("dota 2", "Dota 2", "MOBA", "#ff5a4c"),
        ("call of duty", "Call of Duty", "FPS", "#7ed957"),
        ("red dead", "Red Dead Redemption 2", "Open world", "#b94848"),
    ];
    for (needle, name, genre, accent) in checks {
        if low.contains(needle) {
            return Some(GameRule {
                name: (*name).into(),
                exe: String::new(),
                genre: (*genre).into(),
                slug: slugify(name),
                accent: (*accent).into(),
            });
        }
    }
    None
}
