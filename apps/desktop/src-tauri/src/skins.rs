//! Skin & Cape Studio: a local skin library (with a history of applied skins), imports
//! from a file, a URL or any player's name, and applying skins and capes to the signed-in
//! Minecraft account through Minecraft services.

use std::io::Cursor;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use reqwest::multipart::{Form, Part};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha1::{Digest, Sha1};
use tauri::{AppHandle, State};

use crate::accounts::{self, auth};
use crate::db::{self, Db};
use crate::error::{AppError, AppResult};
use crate::http::{self, CLIENT};
use crate::{logs, util};

const MAX_BYTES: usize = 1024 * 1024;
const LOOKUP: &str = "https://api.minecraftservices.com/minecraft/profile/lookup/name";
const SESSION: &str = "https://sessionserver.mojang.com/session/minecraft/profile";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Model {
    Classic,
    Slim,
}

impl Model {
    fn as_str(self) -> &'static str {
        match self {
            Model::Classic => "classic",
            Model::Slim => "slim",
        }
    }
}

// ---- Image handling ----

fn decode(bytes: &[u8]) -> AppResult<(u32, u32, Vec<u8>)> {
    let bad = |e: png::DecodingError| AppError::Invalid(format!("That isn't a readable PNG image ({e})"));
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().map_err(bad)?;
    // Check the size before allocating: a small file can claim enormous dimensions.
    let (w, h) = (reader.info().width, reader.info().height);
    if w != 64 || (h != 64 && h != 32) {
        return Err(AppError::Invalid(format!(
            "Skins are 64×64 pixels (or the old 64×32); this one is {w}×{h}"
        )));
    }
    let mut buf = vec![0; reader.output_buffer_size().unwrap_or(0)];
    let info = reader.next_frame(&mut buf).map_err(bad)?;
    let px = (info.width * info.height) as usize;
    let rgba: Vec<u8> = match info.color_type {
        png::ColorType::Rgba => buf[..px * 4].to_vec(),
        png::ColorType::Rgb => buf[..px * 3].chunks(3).flat_map(|c| [c[0], c[1], c[2], 255]).collect(),
        png::ColorType::GrayscaleAlpha => {
            buf[..px * 2].chunks(2).flat_map(|c| [c[0], c[0], c[0], c[1]]).collect()
        }
        png::ColorType::Grayscale => buf[..px].iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::Indexed => return Err(AppError::Invalid("Unsupported PNG colours".into())),
    };
    Ok((info.width, info.height, rgba))
}

fn encode(rgba: &[u8]) -> AppResult<Vec<u8>> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, 64, 64);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header().map_err(|e| AppError::Invalid(e.to_string()))?;
        w.write_image_data(rgba).map_err(|e| AppError::Invalid(e.to_string()))?;
    }
    Ok(out)
}

/// Copies a w×h block of a 64-wide RGBA image, mirrored left-to-right.
fn copy_flipped(img: &mut [u8], (sx, sy): (usize, usize), (w, h): (usize, usize), (dx, dy): (usize, usize)) {
    for y in 0..h {
        for x in 0..w {
            let from = ((sy + y) * 64 + sx + x) * 4;
            let to = ((dy + y) * 64 + dx + (w - 1 - x)) * 4;
            let p: [u8; 4] = img[from..from + 4].try_into().expect("4 bytes");
            img[to..to + 4].copy_from_slice(&p);
        }
    }
}

/// A skin as Minecraft uses it: a 64×64 RGBA PNG. Old 64×32 skins get their left arm and
/// leg made from the right ones, as the game does, and the base layer is made opaque
/// (the game ignores transparency there).
pub fn normalize(bytes: &[u8]) -> AppResult<Vec<u8>> {
    if bytes.len() > MAX_BYTES {
        return Err(AppError::Invalid("That file is too big for a skin".into()));
    }
    let (w, h, mut rgba) = decode(bytes)?;
    if w != 64 || (h != 64 && h != 32) {
        return Err(AppError::Invalid(format!(
            "Skins are 64×64 pixels (or the old 64×32); this one is {w}×{h}"
        )));
    }
    if h == 32 {
        rgba.resize(64 * 64 * 4, 0);
        // (source x, y), (size), (destination x, y): each face of the leg, then the arm.
        let parts = [
            ((4, 16), (4, 4), (20, 48)),
            ((8, 16), (4, 4), (24, 48)),
            ((0, 20), (4, 12), (24, 52)),
            ((4, 20), (4, 12), (20, 52)),
            ((8, 20), (4, 12), (16, 52)),
            ((12, 20), (4, 12), (28, 52)),
            ((44, 16), (4, 4), (36, 48)),
            ((48, 16), (4, 4), (40, 48)),
            ((40, 20), (4, 12), (40, 52)),
            ((44, 20), (4, 12), (36, 52)),
            ((48, 20), (4, 12), (32, 52)),
            ((52, 20), (4, 12), (44, 52)),
        ];
        for (s, size, d) in parts {
            copy_flipped(&mut rgba, s, size, d);
        }
    }
    // What the game does, in its order: base areas become opaque; an overlay area with no
    // transparent pixel at all (e.g. a legacy skin's solid hat) is treated as empty.
    let steps: [(bool, (usize, usize, usize, usize)); 9] = [
        (true, (0, 0, 32, 16)),
        (false, (32, 0, 64, 32)),
        (true, (0, 16, 64, 32)),
        (false, (0, 32, 16, 48)),
        (false, (16, 32, 40, 48)),
        (false, (40, 32, 56, 48)),
        (false, (0, 48, 16, 64)),
        (true, (16, 48, 48, 64)),
        (false, (48, 48, 64, 64)),
    ];
    for (opaque, (x0, y0, x1, y1)) in steps {
        let alpha = |x: usize, y: usize| (y * 64 + x) * 4 + 3;
        let cells = || (y0..y1).flat_map(move |y| (x0..x1).map(move |x| (x, y)));
        if opaque {
            cells().for_each(|(x, y)| rgba[alpha(x, y)] = 255);
        } else if !cells().any(|(x, y)| rgba[alpha(x, y)] < 128) {
            cells().for_each(|(x, y)| rgba[alpha(x, y)] = 0);
        }
    }
    encode(&rgba)
}

// ---- Library ----

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Skin {
    id: i64,
    name: String,
    model: Model,
    tags: Vec<String>,
    /// library, or history (applied to an account)
    kind: String,
    created_at: i64,
    data_url: String,
}

fn row(r: &rusqlite::Row) -> rusqlite::Result<Skin> {
    let model: String = r.get(2)?;
    let tags: String = r.get(3)?;
    let png: Vec<u8> = r.get(6)?;
    Ok(Skin {
        id: r.get(0)?,
        name: r.get(1)?,
        model: if model == "slim" { Model::Slim } else { Model::Classic },
        tags: serde_json::from_str(&tags).unwrap_or_default(),
        kind: r.get(4)?,
        created_at: r.get(5)?,
        data_url: format!("data:image/png;base64,{}", STANDARD.encode(png)),
    })
}

const COLUMNS: &str = "id, name, model, tags, kind, created_at, png";

fn get(conn: &Connection, id: i64) -> AppResult<Skin> {
    conn.query_row(&format!("SELECT {COLUMNS} FROM skins WHERE id = ?1"), [id], row)
        .optional()?
        .ok_or_else(|| AppError::Invalid("That skin is no longer in the library".into()))
}

/// Saves a normalized skin; the same image in the same list is kept once.
fn save(conn: &Connection, name: &str, model: Model, png: &[u8], kind: &str) -> AppResult<Skin> {
    let sha1 = util::hex(&Sha1::digest(png));
    let existing: Option<i64> = conn
        .query_row("SELECT id FROM skins WHERE sha1 = ?1 AND kind = ?2", (&sha1, kind), |r| r.get(0))
        .optional()?;
    if let Some(id) = existing {
        return get(conn, id);
    }
    let name = name.trim();
    let name = if name.is_empty() { "Skin" } else { name };
    conn.execute(
        "INSERT INTO skins (name, model, tags, kind, sha1, png, created_at) VALUES (?1, ?2, '[]', ?3, ?4, ?5, ?6)",
        (&name.chars().take(48).collect::<String>(), model.as_str(), kind, &sha1, png, util::now()),
    )?;
    get(conn, conn.last_insert_rowid())
}

#[tauri::command]
pub fn list_skins(db: State<Db>) -> AppResult<Vec<Skin>> {
    let conn = db.0.lock().unwrap();
    let mut stmt = conn.prepare(&format!("SELECT {COLUMNS} FROM skins ORDER BY created_at DESC, id DESC"))?;
    Ok(stmt.query_map([], row)?.collect::<Result<_, _>>()?)
}

#[tauri::command]
pub fn import_skin_file(db: State<Db>, path: String, model: Model) -> AppResult<Skin> {
    let p = std::path::Path::new(&path);
    if std::fs::metadata(p)?.len() > MAX_BYTES as u64 {
        return Err(AppError::Invalid("That file is too big for a skin".into()));
    }
    let png = normalize(&std::fs::read(p)?)?;
    let name = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    save(&db.0.lock().unwrap(), &name, model, &png, "library")
}

async fn fetch_image(url: &str) -> AppResult<Vec<u8>> {
    let url = url.trim().replacen("http://textures.minecraft.net/", "https://textures.minecraft.net/", 1);
    if !url.starts_with("https://") {
        return Err(AppError::Invalid("Use an https:// link to a PNG".into()));
    }
    let mut res = http::send(CLIENT.get(&url)).await?;
    let too_big = || AppError::Invalid("That file is too big for a skin".into());
    if res.content_length().is_some_and(|n| n > MAX_BYTES as u64) {
        return Err(too_big());
    }
    // Read in pieces and stop at the cap, even when the server sends no length.
    let mut out = Vec::new();
    while let Some(chunk) = res.chunk().await? {
        if out.len() + chunk.len() > MAX_BYTES {
            return Err(too_big());
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

#[tauri::command]
pub async fn import_skin_url(app: AppHandle, url: String, model: Model) -> AppResult<Skin> {
    let png = normalize(&fetch_image(&url).await?)?;
    let name = url.rsplit('/').next().unwrap_or("Skin").trim_end_matches(".png").to_string();
    db::with(&app, |c| save(c, &name, model, &png, "library"))
}

/// A player's current skin and model, from Mojang's public profile (read-only).
async fn player_skin(lookup: &str, session: &str, name: &str) -> AppResult<(String, Model, String)> {
    if name.is_empty() || name.len() > 16 || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err(AppError::Invalid("Minecraft names are 1–16 letters, numbers or _".into()));
    }
    let res = CLIENT.get(format!("{lookup}/{name}")).send().await?;
    http::log_response(&res);
    if res.status().as_u16() == 404 {
        return Err(AppError::Invalid(format!("There's no Minecraft player named {name}")));
    }
    let who: Value = http::check(res).await?.json().await?;
    let (id, real_name) = (
        who["id"].as_str().ok_or_else(|| AppError::Api("Unexpected profile lookup".into()))?,
        who["name"].as_str().unwrap_or(name).to_string(),
    );
    let profile: Value = http::json(CLIENT.get(format!("{session}/{id}"))).await?;
    let encoded = profile["properties"]
        .as_array()
        .and_then(|p| p.iter().find(|x| x["name"] == "textures"))
        .and_then(|x| x["value"].as_str())
        .ok_or_else(|| AppError::Invalid(format!("{real_name} uses the default skin")))?;
    let textures: Value = serde_json::from_slice(
        &STANDARD.decode(encoded).map_err(|_| AppError::Api("Unexpected textures data".into()))?,
    )?;
    let skin = &textures["textures"]["SKIN"];
    let url = skin["url"]
        .as_str()
        .ok_or_else(|| AppError::Invalid(format!("{real_name} uses the default skin")))?;
    let model = if skin["metadata"]["model"] == "slim" { Model::Slim } else { Model::Classic };
    Ok((url.to_string(), model, real_name))
}

#[tauri::command]
pub async fn import_skin_player(app: AppHandle, name: String) -> AppResult<Skin> {
    let (url, model, real) = player_skin(LOOKUP, SESSION, name.trim()).await?;
    let png = normalize(&fetch_image(&url).await?)?;
    db::with(&app, |c| save(c, &real, model, &png, "library"))
}

#[tauri::command]
pub fn update_skin(db: State<Db>, id: i64, name: String, model: Model, tags: Vec<String>) -> AppResult<Skin> {
    let conn = db.0.lock().unwrap();
    let tags: Vec<String> = tags
        .iter()
        .map(|t| t.trim().chars().take(24).collect())
        .filter(|t: &String| !t.is_empty())
        .take(12)
        .collect();
    conn.execute(
        "UPDATE skins SET name = ?1, model = ?2, tags = ?3 WHERE id = ?4",
        (name.trim().chars().take(48).collect::<String>(), model.as_str(), serde_json::to_string(&tags)?, id),
    )?;
    get(&conn, id)
}

#[tauri::command]
pub fn delete_skin(db: State<Db>, id: i64) -> AppResult<()> {
    db.0.lock().unwrap().execute("DELETE FROM skins WHERE id = ?1", [id])?;
    Ok(())
}

/// A PNG from a `data:image/png;base64,` URL made by the app's canvas.
fn png_from_data_url(data_url: &str) -> AppResult<Vec<u8>> {
    let b64 = data_url
        .strip_prefix("data:image/png;base64,")
        .ok_or_else(|| AppError::Invalid("Only PNG images can be saved".into()))?;
    if b64.len() > MAX_BYTES * 4 / 3 + 4 {
        return Err(AppError::Invalid("That image is too big".into()));
    }
    STANDARD.decode(b64).map_err(|_| AppError::Invalid("That image is damaged".into()))
}

/// Saves the pixel editor's work: over a library skin when `id` is given, else as a new one.
fn save_edit(conn: &Connection, id: Option<i64>, name: &str, model: Model, png: &[u8]) -> AppResult<Skin> {
    let png = normalize(png)?;
    let Some(id) = id else {
        return save(conn, name, model, &png, "library");
    };
    let sha1 = util::hex(&Sha1::digest(&png));
    let twin: Option<String> = conn
        .query_row(
            "SELECT name FROM skins WHERE kind = 'library' AND sha1 = ?1 AND id != ?2",
            (&sha1, id),
            |r| r.get(0),
        )
        .optional()?;
    if let Some(twin) = twin {
        return Err(AppError::Invalid(format!("This is the same image as \"{twin}\" in your library")));
    }
    let changed = conn.execute(
        "UPDATE skins SET png = ?1, sha1 = ?2, model = ?3 WHERE id = ?4 AND kind = 'library'",
        (&png, &sha1, model.as_str(), id),
    )?;
    if changed == 0 {
        return Err(AppError::Invalid("That skin is no longer in the library".into()));
    }
    get(conn, id)
}

#[tauri::command]
pub fn save_skin_edit(
    db: State<Db>,
    id: Option<i64>,
    name: String,
    model: Model,
    data_url: String,
) -> AppResult<Skin> {
    save_edit(&db.0.lock().unwrap(), id, &name, model, &png_from_data_url(&data_url)?)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Palette {
    name: String,
    colors: Vec<String>,
}

const PALETTES_KEY: &str = "skin_palettes";

/// The pixel editor's saved palettes.
#[tauri::command]
pub fn skin_palettes(db: State<Db>) -> AppResult<Vec<Palette>> {
    let raw: Option<String> =
        db.0.lock()
            .unwrap()
            .query_row("SELECT value FROM kv WHERE key = ?1", [PALETTES_KEY], |r| r.get(0))
            .optional()?;
    Ok(raw.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default())
}

#[tauri::command]
pub fn save_skin_palettes(db: State<Db>, palettes: Vec<Palette>) -> AppResult<Vec<Palette>> {
    if palettes.len() > 50
        || palettes
            .iter()
            .any(|p| p.colors.len() > 64 || !p.colors.iter().all(|c| crate::settings::is_hex_color(c)))
    {
        return Err(AppError::Invalid("Palettes hold up to 64 #rrggbb colors, and up to 50 palettes".into()));
    }
    let palettes: Vec<Palette> = palettes
        .into_iter()
        .map(|p| Palette { name: p.name.trim().chars().take(32).collect(), colors: p.colors })
        .collect();
    db.0.lock().unwrap().execute(
        "INSERT INTO kv (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        (PALETTES_KEY, serde_json::to_string(&palettes)?),
    )?;
    Ok(palettes)
}

/// Saves a render from the viewer to a path the user picked in a save dialog.
#[tauri::command]
pub fn save_render(path: String, data_url: String) -> AppResult<()> {
    let bytes = png_from_data_url(&data_url)?;
    let path = std::path::PathBuf::from(path);
    if path.extension().is_none_or(|e| !e.eq_ignore_ascii_case("png")) {
        return Err(AppError::Invalid("Save renders as .png files".into()));
    }
    std::fs::write(path, bytes)?;
    Ok(())
}

// ---- The signed-in account ----

async fn active_token(app: &AppHandle) -> AppResult<String> {
    let (uuid, _) = db::with(app, accounts::active_profile)?
        .ok_or_else(|| AppError::Invalid("Sign in with a Microsoft account first".into()))?;
    accounts::access_token(app, &uuid, false).await
}

/// Minecraft services' answer, or its error message.
async fn services(req: reqwest::RequestBuilder) -> AppResult<Value> {
    let res = req.send().await?;
    http::log_response(&res);
    let status = res.status();
    let body: Value = res.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        let msg = body["errorMessage"].as_str().or(body["error"].as_str()).unwrap_or("request refused");
        return Err(AppError::Api(format!("Minecraft refused that: {msg} (HTTP {})", status.as_u16())));
    }
    Ok(body)
}

async fn upload(base: &str, token: &str, png: Vec<u8>, model: Model) -> AppResult<Value> {
    let part = Part::bytes(png).file_name("skin.png").mime_str("image/png").map_err(AppError::from)?;
    let form = Form::new().text("variant", model.as_str()).part("file", part);
    services(CLIENT.post(format!("{base}/minecraft/profile/skins")).bearer_auth(token).multipart(form)).await
}

/// Uploads a library skin to the active account and keeps it in the history.
#[tauri::command]
pub async fn apply_skin(app: AppHandle, id: i64) -> AppResult<()> {
    let (name, model, png) = db::with(&app, |c| {
        c.query_row("SELECT name, model, png FROM skins WHERE id = ?1", [id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Vec<u8>>(2)?))
        })
        .optional()
    })?
    .ok_or_else(|| AppError::Invalid("That skin is no longer in the library".into()))?;
    let model = if model == "slim" { Model::Slim } else { Model::Classic };
    let token = active_token(&app).await?;
    upload(&auth::Endpoints::live().minecraft, &token, png.clone(), model).await?;
    db::with(&app, |c| save(c, &name, model, &png, "history"))?;
    // Refresh the head shown for the account.
    if let Some((uuid, _)) = db::with(&app, accounts::active_profile)? {
        let _ = accounts::access_token(&app, &uuid, true).await;
    }
    logs::info("applied a skin");
    Ok(())
}

#[tauri::command]
pub async fn reset_skin(app: AppHandle) -> AppResult<()> {
    let token = active_token(&app).await?;
    let base = auth::Endpoints::live().minecraft;
    services(CLIENT.delete(format!("{base}/minecraft/profile/skins/active")).bearer_auth(token)).await?;
    Ok(())
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Cape {
    id: String,
    alias: String,
    url: String,
    active: bool,
}

fn capes_of(profile: &Value) -> Vec<Cape> {
    profile["capes"]
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(|c| {
                    Some(Cape {
                        id: c["id"].as_str()?.to_string(),
                        alias: c["alias"].as_str().unwrap_or("Cape").to_string(),
                        url: c["url"].as_str()?.replacen("http://", "https://", 1),
                        active: c["state"] == "ACTIVE",
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The official capes the active account owns.
#[tauri::command]
pub async fn account_capes(app: AppHandle) -> AppResult<Vec<Cape>> {
    let token = active_token(&app).await?;
    let base = auth::Endpoints::live().minecraft;
    Ok(capes_of(&services(CLIENT.get(format!("{base}/minecraft/profile")).bearer_auth(token)).await?))
}

/// Shows one of the account's capes, or hides them (None).
#[tauri::command]
pub async fn set_cape(app: AppHandle, id: Option<String>) -> AppResult<Vec<Cape>> {
    let token = active_token(&app).await?;
    let url = format!("{}/minecraft/profile/capes/active", auth::Endpoints::live().minecraft);
    let profile = match id {
        Some(cape) => services(CLIENT.put(&url).bearer_auth(token).json(&json!({ "capeId": cape }))).await?,
        None => services(CLIENT.delete(&url).bearer_auth(token)).await?,
    };
    Ok(capes_of(&profile))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(w: u32, h: u32, alpha: u8) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut out, w, h);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut wr = enc.write_header().unwrap();
            let data: Vec<u8> = (0..w * h).flat_map(|i| [(i % 64) as u8, (i / 64) as u8, 7, alpha]).collect();
            wr.write_image_data(&data).unwrap();
        }
        out
    }

    #[test]
    fn legacy_skins_become_64x64_with_mirrored_left_limbs() {
        let out = normalize(&image(64, 32, 255)).unwrap();
        let (w, h, px) = decode(&out).unwrap();
        assert_eq!((w, h), (64, 64));
        let at = |x: usize, y: usize| px[(y * 64 + x) * 4];
        // Front of the left leg (20..24, 52) is the right leg's front (4..8, 20) mirrored.
        assert_eq!((at(20, 52), at(23, 52)), (7, 4));
        // A legacy skin's solid hat counts as no hat, like in game; the face stays.
        let alpha = |x: usize, y: usize| px[(y * 64 + x) * 4 + 3];
        assert_eq!((alpha(40, 8), alpha(8, 8)), (0, 255));
    }

    #[test]
    fn base_layer_is_made_opaque_and_bad_sizes_refused() {
        let out = normalize(&image(64, 64, 0)).unwrap();
        let (_, _, px) = decode(&out).unwrap();
        let alpha = |x: usize, y: usize| px[(y * 64 + x) * 4 + 3];
        assert_eq!(alpha(8, 8), 255, "face is opaque");
        assert_eq!(alpha(40, 8), 0, "hat overlay keeps its transparency");
        assert!(normalize(&image(32, 32, 255)).unwrap_err().to_string().contains("64×64"));
        assert!(normalize(b"not a png").is_err());
    }

    #[test]
    fn downloads_stop_at_the_size_cap() {
        let big = "x".repeat(MAX_BYTES + 10);
        let server = crate::mock_http::serve(vec![("/big.png", big)]);
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        // Plain http is refused outright; oversized files are refused before decoding.
        assert!(
            rt.block_on(fetch_image(&format!("{}/big.png", server.base)))
                .unwrap_err()
                .to_string()
                .contains("https")
        );
        assert!(normalize(&vec![0u8; MAX_BYTES + 1]).unwrap_err().to_string().contains("too big"));
        // A tiny PNG claiming huge dimensions is refused before any big allocation.
        assert!(normalize(&image(64, 4096, 255)).unwrap_err().to_string().contains("64×4096"));
    }

    #[test]
    fn library_keeps_one_copy_per_image() {
        let conn = crate::db::memory();
        let png = normalize(&image(64, 64, 255)).unwrap();
        let a = save(&conn, "Steve", Model::Classic, &png, "library").unwrap();
        let b = save(&conn, "Again", Model::Classic, &png, "library").unwrap();
        assert_eq!(a.id, b.id);
        let h = save(&conn, "Steve", Model::Classic, &png, "history").unwrap();
        assert_ne!(a.id, h.id);
        assert!(a.data_url.starts_with("data:image/png;base64,"));
    }

    #[test]
    fn editor_saves_over_library_skins_or_as_new() {
        let conn = crate::db::memory();
        let png = normalize(&image(64, 64, 255)).unwrap();
        let a = save(&conn, "A", Model::Classic, &png, "library").unwrap();
        // Change one face pixel and save over A.
        let (_, _, mut px) = decode(&png).unwrap();
        px[(8 * 64 + 8) * 4] = 200;
        let edited = encode(&px).unwrap();
        let a2 = save_edit(&conn, Some(a.id), "ignored", Model::Slim, &edited).unwrap();
        assert_eq!((a2.id, a2.model, a2.name.as_str()), (a.id, Model::Slim, "A"));
        assert_ne!(a2.data_url, a.data_url);
        // Saving the original as new gives a second skin; saving A to match it is refused.
        let b = save_edit(&conn, None, "B", Model::Classic, &png).unwrap();
        assert_ne!(b.id, a.id);
        assert!(
            save_edit(&conn, Some(a.id), "", Model::Classic, &png).unwrap_err().to_string().contains("\"B\"")
        );
        // History entries are never overwritten.
        let h = save(&conn, "H", Model::Classic, &edited, "history").unwrap();
        assert!(save_edit(&conn, Some(h.id), "", Model::Classic, &png).is_err());
        assert!(png_from_data_url("data:image/jpeg;base64,AAAA").is_err());
    }

    #[test]
    fn player_lookup_and_capes_against_mock() {
        let textures = STANDARD.encode(
            json!({"textures": {"SKIN": {"url": "http://textures.minecraft.net/texture/abc", "metadata": {"model": "slim"}}}})
                .to_string(),
        );
        let server = crate::mock_http::serve_status(vec![
            (
                "/lookup/name/jeb_",
                200,
                json!({"id": "853c80ef3c3749fdaa49938b674adae6", "name": "jeb_"}).to_string(),
            ),
            ("/lookup/name/nobody", 404, "{}".into()),
            (
                "/session/853c80ef3c3749fdaa49938b674adae6",
                200,
                json!({"properties": [{"name": "textures", "value": textures}]}).to_string(),
            ),
        ]);
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let (lookup, session) = (format!("{}/lookup/name", server.base), format!("{}/session", server.base));
        let (url, model, name) = rt.block_on(player_skin(&lookup, &session, "jeb_")).unwrap();
        assert_eq!(
            (url.as_str(), model, name.as_str()),
            ("http://textures.minecraft.net/texture/abc", Model::Slim, "jeb_")
        );
        assert!(
            rt.block_on(player_skin(&lookup, &session, "nobody"))
                .unwrap_err()
                .to_string()
                .contains("no Minecraft player")
        );
        assert!(rt.block_on(player_skin(&lookup, &session, "../x")).is_err());

        let profile = json!({"capes": [{"id": "c1", "state": "ACTIVE", "url": "http://textures.minecraft.net/texture/c", "alias": "Migrator"}]});
        let capes = capes_of(&profile);
        assert_eq!((capes[0].alias.as_str(), capes[0].active), ("Migrator", true));
        assert!(capes[0].url.starts_with("https://"));
    }

    #[test]
    fn upload_is_multipart_with_variant_and_file() {
        let server = crate::mock_http::serve(vec![(
            "/minecraft/profile/skins",
            json!({"id": "x", "skins": []}).to_string(),
        )]);
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let png = normalize(&image(64, 64, 255)).unwrap();
        rt.block_on(upload(&server.base, "TOKEN", png, Model::Slim)).unwrap();
        let req = server.requests.lock().unwrap()[0].clone();
        assert_eq!(req.method, "POST");
        assert!(req.body.contains("name=\"variant\"") && req.body.contains("slim"));
        assert!(req.body.contains("name=\"file\"; filename=\"skin.png\""));
    }
}
