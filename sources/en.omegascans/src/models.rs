use crate::BASE_URL;
use aidoku::{
	Chapter, ContentRating, Manga, MangaStatus, Viewer,
	alloc::{String, Vec, vec},
	imports::{html::Html, std::parse_date},
	prelude::*,
};
use serde::Deserialize;

#[derive(Deserialize)]
pub struct Meta {
	pub current_page: i32,
	pub last_page: i32,
}

#[derive(Deserialize)]
pub struct List<T> {
	pub meta: Meta,
	pub data: Vec<T>,
}

#[derive(Deserialize)]
pub struct Tag {
	pub name: String,
}

#[derive(Deserialize)]
pub struct Series {
	pub id: i32,
	pub title: String,
	pub series_slug: String,
	pub thumbnail: Option<String>,
	pub description: Option<String>,
	pub author: Option<String>,
	pub studio: Option<String>,
	pub status: Option<String>,
	pub tags: Option<Vec<Tag>>,
	pub badge: Option<String>,
}

fn credit(name: Option<String>) -> Option<Vec<String>> {
	name.map(|name| String::from(name.trim()))
		.filter(|name| !name.is_empty() && name != "-")
		.map(|name| vec![name])
}

impl From<Series> for Manga {
	fn from(series: Series) -> Self {
		// the badge is text, such as "DOUJINSHI" or "Manga"
		let badge = series.badge.unwrap_or_default().to_lowercase();
		let is_manga = badge.starts_with("douj") || badge.trim() == "manga";
		Manga {
			url: Some(format!("{BASE_URL}/series/{}", series.series_slug)),
			key: series.series_slug,
			title: series.title,
			cover: series.thumbnail.filter(|url| !url.is_empty()),
			authors: credit(series.author),
			artists: credit(series.studio),
			description: series
				.description
				.and_then(|description| Html::parse(description).ok())
				.and_then(|html| html.select_first("body")?.text())
				.filter(|description| !description.is_empty()),
			tags: series
				.tags
				.map(|tags| tags.into_iter().map(|tag| tag.name).collect()),
			status: match series.status.as_deref() {
				Some("Ongoing") => MangaStatus::Ongoing,
				Some("Completed" | "Finished") => MangaStatus::Completed,
				Some("Dropped") => MangaStatus::Cancelled,
				Some("Hiatus") => MangaStatus::Hiatus,
				_ => MangaStatus::Unknown,
			},
			content_rating: ContentRating::NSFW,
			viewer: if is_manga {
				Viewer::RightToLeft
			} else {
				Viewer::Webtoon
			},
			..Default::default()
		}
	}
}

#[derive(Deserialize)]
pub struct SeriesChapter {
	pub chapter_name: String,
	pub chapter_title: Option<String>,
	pub chapter_slug: String,
	pub chapter_thumbnail: Option<String>,
	pub created_at: Option<String>,
	pub price: Option<i32>,
}

impl SeriesChapter {
	pub fn into_chapter(self, series_slug: &str) -> Chapter {
		let name = self.chapter_name.trim();
		let chapter_number = name
			.strip_prefix("Chapter ")
			.and_then(|number| number.parse::<f32>().ok());
		let title = self
			.chapter_title
			.map(|title| String::from(title.trim()))
			.filter(|title| !title.is_empty());
		Chapter {
			// names of special chapters aren't numbers
			title: match (chapter_number, title) {
				(None, Some(title)) => Some(format!("{name} - {title}")),
				(None, None) => Some(name.into()),
				(Some(_), title) => title,
			},
			chapter_number,
			date_uploaded: self.created_at.and_then(|date| {
				parse_date(date.get(..19)?.replace('T', " "), "yyyy-MM-dd HH:mm:ss")
			}),
			url: Some(format!(
				"{BASE_URL}/series/{series_slug}/{}",
				self.chapter_slug
			)),
			key: self.chapter_slug,
			thumbnail: self.chapter_thumbnail.filter(|url| !url.is_empty()),
			// has to be bought on the website
			locked: self.price.unwrap_or(0) > 0,
			..Default::default()
		}
	}
}

#[derive(Deserialize)]
pub struct ChapterResponse {
	#[serde(default)]
	pub paywall: bool,
	pub chapter: ChapterContent,
}

#[derive(Deserialize)]
pub struct ChapterContent {
	pub chapter_data: Option<ChapterData>,
}

#[derive(Deserialize)]
pub struct ChapterData {
	pub images: Option<Vec<String>>,
}
