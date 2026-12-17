//! Minecraft: Java Edition news and patch notes from Mojang's launcher content feed
//! (the same one the official launcher shows), for the Home screen.

use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};
use crate::http::{self, CLIENT};

const BASE: &str = "https://launchercontent.mojang.com";

#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct NewsItem {
    /// For patch notes, what `patch_notes` takes.
    id: String,
    /// news | release | snapshot
    kind: String,
    title: String,
    /// YYYY-MM-DD
    date: String,
    text: String,
    image: Option<String>,
    /// The article on minecraft.net (news only).
    url: Option<String>,
}

#[derive(Deserialize)]
struct Feed<T> {
    entries: Vec<T>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct News {
    id: String,
    title: String,
    category: String,
    date: String,
    text: String,
    play_page_image: Option<Image>,
    read_more_link: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Patch {
    id: String,
    title: String,
    #[serde(rename = "type")]
    kind: String,
    date: String,
    short_text: String,
    image: Option<Image>,
}

#[derive(Deserialize)]
struct Image {
    url: String,
}

#[derive(Deserialize)]
struct PatchBody {
    body: String,
}

fn image(i: Option<Image>) -> Option<String> {
    i.map(|i| i.url).filter(|u| u.starts_with('/')).map(|u| format!("{BASE}{u}"))
}

/// The newest Java news and patch notes, newest first.
#[tauri::command]
pub async fn minecraft_news() -> AppResult<Vec<NewsItem>> {
    let news: Feed<News> = http::json(CLIENT.get(format!("{BASE}/v2/news.json"))).await?;
    let patches: Feed<Patch> = http::json(CLIENT.get(format!("{BASE}/v2/javaPatchNotes.json"))).await?;
    Ok(merge(news.entries, patches.entries))
}

fn merge(news: Vec<News>, patches: Vec<Patch>) -> Vec<NewsItem> {
    let news =
        news.into_iter().filter(|n| n.category == "Minecraft: Java Edition").take(6).map(|n| NewsItem {
            id: n.id,
            kind: "news".into(),
            title: n.title,
            date: n.date,
            text: n.text,
            image: image(n.play_page_image),
            url: n.read_more_link.filter(|u| u.starts_with("https://")),
        });
    let patches = patches.into_iter().take(4).map(|p| NewsItem {
        id: p.id,
        kind: p.kind,
        title: p.title,
        date: p.date.chars().take(10).collect(),
        text: p.short_text,
        image: image(p.image),
        url: None,
    });
    let mut all: Vec<NewsItem> = news.chain(patches).collect();
    all.sort_by(|a, b| b.date.cmp(&a.date));
    all
}

/// One version's patch notes, as HTML (shown through the sanitizing Markdown view).
#[tauri::command]
pub async fn patch_notes(id: String) -> AppResult<String> {
    if id.is_empty()
        || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
        || id.contains("..")
    {
        return Err(AppError::Invalid("Unknown patch notes".into()));
    }
    let p: PatchBody = http::json(CLIENT.get(format!("{BASE}/v2/javaPatchNotes/{id}.json"))).await?;
    Ok(p.body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_java_news_and_patch_notes_newest_first() {
        let news: Vec<News> = serde_json::from_str(
            r#"[{"id":"a","title":"Java news","category":"Minecraft: Java Edition","date":"2026-11-27","text":"t",
                 "playPageImage":{"url":"/v2/images/a.jpg"},"readMoreLink":"https://www.minecraft.net/a"},
                {"id":"b","title":"Bedrock","category":"Minecraft for Windows","date":"2026-12-17","text":"t"}]"#,
        )
        .unwrap();
        let patches: Vec<Patch> = serde_json::from_str(
            r#"[{"id":"26-4-1","title":"26.4.1","type":"release","date":"2026-12-17T14:36:40.000Z","shortText":"s",
                 "image":{"url":"https://elsewhere.example/x.jpg"}}]"#,
        )
        .unwrap();
        let got = merge(news, patches);
        assert_eq!(got.iter().map(|n| n.id.as_str()).collect::<Vec<_>>(), ["26-4-1", "a"]);
        assert_eq!(got[0].date, "2026-12-17");
        assert_eq!(got[0].image, None, "images only come from Mojang's own host");
        assert_eq!(got[1].image.as_deref(), Some("https://launchercontent.mojang.com/v2/images/a.jpg"));
    }
}
