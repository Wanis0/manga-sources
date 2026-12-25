#![no_std]
use aidoku::{
	Chapter, ContentRating, DeepLinkHandler, DeepLinkResult, FilterValue, ImageRequestProvider,
	Listing, ListingProvider, Manga, MangaPageResult, MangaStatus, Page, PageContent, PageContext,
	Result, Source, Viewer,
	alloc::{String, Vec, string::ToString},
	helpers::uri::QueryParameters,
	imports::{net::Request, std::parse_date},
	prelude::*,
};
use serde::{Deserialize, de::DeserializeOwned};

const BASE_URL: &str = "https://astral-manga.fr";
const IMAGE_URL: &str = "https://cdn.astral-manga.fr";
const PAGE_SIZE: usize = 12;

const SORT_OPTIONS: [&str; 5] = ["popularity", "publishDate", "createdAt", "note", "title"];

struct AstralManga;

#[derive(Deserialize)]
struct SearchDto {
	mangas: Vec<MangaDto>,
	total: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MangaDto {
	title: String,
	description: Option<String>,
	url_id: String,
	#[serde(default)]
	is_adult: bool,
	status: Option<String>,
	r#type: Option<String>,
	cover: Option<CoverDto>,
	#[serde(default)]
	genres: Vec<NameDto>,
	#[serde(default)]
	authors: Vec<NameDto>,
	#[serde(default)]
	artists: Vec<NameDto>,
	#[serde(default)]
	chapters: Vec<ChapterDto>,
}

#[derive(Deserialize)]
struct CoverDto {
	image: Option<LinkDto>,
}

#[derive(Deserialize)]
struct LinkDto {
	link: String,
}

#[derive(Deserialize)]
struct NameDto {
	name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChapterDto {
	id: String,
	name: Option<String>,
	order_id: f32,
	publish_date: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ImageDto {
	link: String,
	order_id: i32,
	chapter_id: String,
}

/// Images are either a complete url, or the path of a file in the storage of the site.
fn image_url(link: &str) -> String {
	match link.strip_prefix("s3:") {
		Some(path) => format!("{IMAGE_URL}/{}", path.replace(' ', "%20")),
		None => link.into(),
	}
}

fn names(list: Vec<NameDto>) -> Option<Vec<String>> {
	(!list.is_empty()).then(|| list.into_iter().map(|item| item.name).collect())
}

impl MangaDto {
	fn is_novel(&self) -> bool {
		self.r#type.as_deref() == Some("NOVEL")
	}

	fn update(self, manga: &mut Manga) {
		let has_genre = |name: &str| self.genres.iter().any(|genre| genre.name == name);
		manga.content_rating = if self.is_adult || has_genre("Hentai") {
			ContentRating::NSFW
		} else if has_genre("Mature") || has_genre("Ecchi") {
			ContentRating::Suggestive
		} else {
			ContentRating::Safe
		};
		manga.viewer = match self.r#type.as_deref() {
			Some("MANHWA" | "MANHUA") => Viewer::Webtoon,
			Some("MANGA") => Viewer::RightToLeft,
			_ => Viewer::Unknown,
		};
		manga.status = match self.status.as_deref() {
			Some("ON_GOING") => MangaStatus::Ongoing,
			Some("COMPLETED") => MangaStatus::Completed,
			Some("HIATUS") => MangaStatus::Hiatus,
			Some("CANCELLED") => MangaStatus::Cancelled,
			_ => MangaStatus::Unknown,
		};
		manga.url = Some(format!("{BASE_URL}/manga/{}", self.url_id));
		manga.title = self.title;
		manga.description = self.description;
		manga.cover = self
			.cover
			.and_then(|cover| cover.image)
			.map(|image| image_url(&image.link));
		manga.tags = names(self.genres);
		manga.authors = names(self.authors);
		manga.artists = names(self.artists);
	}
}

fn parse_chapter(chapter: ChapterDto, manga_key: &str) -> Chapter {
	Chapter {
		url: Some(format!(
			"{BASE_URL}/manga/{manga_key}/chapter/{}",
			chapter.id
		)),
		key: chapter.id,
		title: chapter.name.filter(|name| !name.is_empty()),
		chapter_number: Some(chapter.order_id),
		date_uploaded: chapter
			.publish_date
			.as_deref()
			// e.g. "$D2026-12-25T17:00:00.000Z"
			.and_then(|date| date.trim_start_matches("$D").get(..19))
			.and_then(|date| parse_date(date.replace('T', " "), "yyyy-MM-dd HH:mm:ss")),
		..Default::default()
	}
}

/// The data that a page of the site is made from, which is split between multiple scripts.
fn get_page_data(url: &str) -> Result<String> {
	let html = Request::get(url)?.html()?;
	let mut data = String::new();
	for script in html.select("script").into_iter().flatten() {
		if let Some(content) = script
			.data()
			.filter(|data| !data.is_empty())
			.or_else(|| script.html())
			&& let Some(json) = content.trim().strip_prefix("self.__next_f.push([1,")
			&& let Some(chunk) = parse_start::<String>(json)
		{
			data.push_str(&chunk);
		}
	}
	Ok(data)
}

/// Parses the value at the start of a text, ignoring what comes after it.
fn parse_start<T: DeserializeOwned>(text: &str) -> Option<T> {
	serde_json::Deserializer::from_str(text)
		.into_iter::<T>()
		.next()?
		.ok()
}

/// Finds the first value of a property with the expected content.
fn find_property<T: DeserializeOwned>(
	data: &str,
	name: &str,
	matches: impl Fn(&T) -> bool,
) -> Option<T> {
	data.split(&format!("\"{name}\":"))
		.skip(1)
		.filter_map(parse_start::<T>)
		.find(matches)
}

fn get_entries(mut params: QueryParameters, page: i32) -> Result<MangaPageResult> {
	params.push("page", Some(&page.to_string()));
	params.push("pageSize", Some(&PAGE_SIZE.to_string()));
	let result =
		Request::get(format!("{BASE_URL}/api/mangas?{params}"))?.json_owned::<SearchDto>()?;
	Ok(MangaPageResult {
		has_next_page: page as usize * PAGE_SIZE < result.total,
		entries: result
			.mangas
			.into_iter()
			// novels can't be read, since their chapters aren't images
			.filter(|entry| !entry.is_novel())
			.map(|entry| {
				let mut manga = Manga {
					key: entry.url_id.clone(),
					..Default::default()
				};
				entry.update(&mut manga);
				manga
			})
			.collect(),
	})
}

fn push_sort(params: &mut QueryParameters, sort: &str) {
	params.push("sortBy", Some(sort));
	params.push(
		"sortOrder",
		Some(if sort == "title" { "asc" } else { "desc" }),
	);
}

impl Source for AstralManga {
	fn new() -> Self {
		Self
	}

	fn get_search_manga_list(
		&self,
		query: Option<String>,
		page: i32,
		filters: Vec<FilterValue>,
	) -> Result<MangaPageResult> {
		let mut params = QueryParameters::new();
		if let Some(query) = query.filter(|query| !query.is_empty()) {
			params.push("query", Some(&query));
		}
		for filter in filters {
			match filter {
				FilterValue::Sort { index, .. } => {
					if let Some(sort) = SORT_OPTIONS.get(index as usize) {
						push_sort(&mut params, sort);
					}
				}
				FilterValue::Select { id, value } if !value.is_empty() => {
					params.push(&id, Some(&value));
				}
				_ => {}
			}
		}
		get_entries(params, page)
	}

	fn get_manga_update(
		&self,
		mut manga: Manga,
		needs_details: bool,
		needs_chapters: bool,
	) -> Result<Manga> {
		let data = get_page_data(&format!("{BASE_URL}/manga/{}", manga.key))?;
		// the page also has other series, without their chapters
		let Some(mut details) =
			find_property::<MangaDto>(&data, "manga", |details| details.url_id == manga.key)
		else {
			bail!("Ce titre n'est plus disponible sur Astral-Manga.");
		};
		let mut chapters = core::mem::take(&mut details.chapters);
		if needs_details {
			details.update(&mut manga);
		}
		if needs_chapters {
			chapters.sort_by(|a, b| b.order_id.total_cmp(&a.order_id));
			manga.chapters = Some(
				chapters
					.into_iter()
					.map(|chapter| parse_chapter(chapter, &manga.key))
					.collect(),
			);
		}
		Ok(manga)
	}

	fn get_page_list(&self, manga: Manga, chapter: Chapter) -> Result<Vec<Page>> {
		let data = get_page_data(&format!(
			"{BASE_URL}/manga/{}/chapter/{}",
			manga.key, chapter.key
		))?;
		let mut images = find_property::<Vec<ImageDto>>(&data, "images", |images| {
			images
				.first()
				.is_some_and(|image| image.chapter_id == chapter.key)
		})
		.unwrap_or_default();
		images.sort_by_key(|image| image.order_id);
		Ok(images
			.into_iter()
			.map(|image| Page {
				content: PageContent::url(image_url(&image.link)),
				..Default::default()
			})
			.collect())
	}
}

impl ListingProvider for AstralManga {
	fn get_manga_list(&self, listing: Listing, page: i32) -> Result<MangaPageResult> {
		let mut params = QueryParameters::new();
		push_sort(&mut params, &listing.id);
		get_entries(params, page)
	}
}

impl ImageRequestProvider for AstralManga {
	fn get_image_request(&self, url: String, _context: Option<PageContext>) -> Result<Request> {
		// pages also need the cookie that the site gives with the chapter, which is added by the app
		Ok(Request::get(url)?.header("Referer", &format!("{BASE_URL}/")))
	}
}

impl DeepLinkHandler for AstralManga {
	fn handle_deep_link(&self, url: String) -> Result<Option<DeepLinkResult>> {
		let Some((_, path)) = url.split_once("/manga/") else {
			return Ok(None);
		};
		let mut parts = path.split(['/', '?', '#']);
		let manga_key = parts.next().unwrap_or_default();
		if manga_key.is_empty() {
			return Ok(None);
		}
		if parts.next() == Some("chapter")
			&& let Some(chapter_key) = parts.next().filter(|key| !key.is_empty())
		{
			return Ok(Some(DeepLinkResult::Chapter {
				manga_key: manga_key.into(),
				key: chapter_key.into(),
			}));
		}
		Ok(Some(DeepLinkResult::Manga {
			key: manga_key.into(),
		}))
	}
}

register_source!(
	AstralManga,
	ListingProvider,
	ImageRequestProvider,
	DeepLinkHandler
);

#[cfg(test)]
mod tests {
	use super::*;
	use aidoku::alloc::vec;
	use aidoku_test::aidoku_test;

	#[aidoku_test]
	fn lists_search_and_filters() {
		for id in ["popularity", "publishDate", "note"] {
			let listing = Listing {
				id: id.into(),
				..Default::default()
			};
			let result = AstralManga.get_manga_list(listing, 1).unwrap();
			println!(
				"{id}: {} {:?}",
				result.entries.len(),
				result.entries[0].title
			);
			assert!(result.entries.len() > 5 && result.has_next_page);
			assert!(result.entries.iter().all(|manga| manga.cover.is_some()));
		}
		let result = AstralManga
			.get_search_manga_list(Some("sensitive".into()), 1, vec![])
			.unwrap();
		assert!(
			result
				.entries
				.iter()
				.any(|manga| manga.title == "sensitive boy")
		);

		let filters = vec![FilterValue::Select {
			id: "type".into(),
			value: "MANHWA".into(),
		}];
		let result = AstralManga.get_search_manga_list(None, 1, filters).unwrap();
		println!("filtered: {}", result.entries.len());
		assert!(!result.entries.is_empty());
		assert!(
			result
				.entries
				.iter()
				.all(|manga| manga.viewer == Viewer::Webtoon)
		);
	}

	#[aidoku_test]
	fn details_chapters_and_pages() {
		let manga = Manga {
			key: "6590f340-0e27-4fba-9d4e-39dbce0e4b0d".into(),
			..Default::default()
		};
		let manga = AstralManga.get_manga_update(manga, true, true).unwrap();
		assert_eq!(manga.title, "sensitive boy");
		assert_eq!(manga.viewer, Viewer::RightToLeft);
		assert!(manga.authors.is_some() && manga.description.is_some());
		let chapters = manga.chapters.clone().unwrap();
		println!("{} chapters, first {:?}", chapters.len(), chapters[0]);
		assert!(chapters.len() >= 35);
		assert!(
			chapters
				.iter()
				.all(|chapter| chapter.date_uploaded.is_some())
		);

		let pages = AstralManga
			.get_page_list(manga, chapters[1].clone())
			.unwrap();
		println!("{} pages, {:?}", pages.len(), pages[0].content);
		assert!(pages.len() > 3);

		// unlike the app, the test runner doesn't keep cookies
		let response = Request::get(chapters[1].url.clone().unwrap())
			.unwrap()
			.send()
			.unwrap();
		let cookie = response.get_header("Set-Cookie").unwrap();
		let PageContent::Url(url, _) = &pages[0].content else {
			panic!("not a url");
		};
		let status = AstralManga
			.get_image_request(url.clone(), None)
			.unwrap()
			.header("Cookie", cookie.split(';').next().unwrap())
			.send()
			.unwrap()
			.status_code();
		assert_eq!(status, 200);
	}
}
