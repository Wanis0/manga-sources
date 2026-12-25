#![no_std]
use aidoku::{
	Chapter, ContentRating, DeepLinkHandler, DeepLinkResult, FilterValue, ImageRequestProvider,
	Listing, ListingProvider, Manga, MangaPageResult, MangaStatus, Page, PageContent, PageContext,
	Result, Source, Viewer,
	alloc::{String, Vec},
	helpers::uri::encode_uri_component,
	imports::{
		html::{Document, Element},
		net::Request,
		std::parse_date,
	},
	prelude::*,
};
use base64::{Engine, engine::general_purpose::STANDARD};

const BASE_URL: &str = "https://manga18.club";

const SORT_OPTIONS: [&str; 3] = ["", "views", "name"];

struct Manga18Club;

/// The slugs of the series and the chapter from a url, e.g. "/manhwa/series/chapter-1".
fn slugs(url: &str) -> Option<(&str, Option<&str>)> {
	let path = url.split_once("/manhwa/")?.1.split(['?', '#']).next()?;
	let mut slugs = path.split('/').filter(|slug| !slug.is_empty());
	Some((slugs.next()?, slugs.next()))
}

fn get_html(url: &str) -> Result<Document> {
	let request = Request::get(url)?.header("Referer", BASE_URL);
	// requests without a user agent are blocked, and only the app adds one
	#[cfg(test)]
	let request = request
		.header("User-Agent", "Aidoku")
		.header("Accept", "*/*");
	Ok(request.html()?)
}

fn get_entries(url: &str) -> Result<MangaPageResult> {
	let html = get_html(url)?;
	let entries = html
		.select("div.story_item")
		.map(|items| {
			items
				.filter_map(|item| {
					let link = item.select_first("div.mg_name a")?;
					Some(Manga {
						key: slugs(&link.attr("href")?)?.0.into(),
						title: link.text()?,
						cover: item.select_first("img").and_then(|img| img.attr("abs:src")),
						..Default::default()
					})
				})
				.collect()
		})
		.unwrap_or_default();
	Ok(MangaPageResult {
		entries,
		has_next_page: html
			.select_first(".pagination > li:last-child:not(.active)")
			.is_some(),
	})
}

/// The value with the given label in the details of a series.
fn info_value(html: &Document, label: &str) -> Option<Element> {
	html.select("div.detail_listInfo div.item")?
		.find(|item| {
			item.select_first("div.info_label")
				.and_then(|element| element.text())
				.is_some_and(|text| text.trim().eq_ignore_ascii_case(label))
		})?
		.select_first("div.info_value")
}

fn info_names(html: &Document, label: &str) -> Option<Vec<String>> {
	let names: Vec<String> = info_value(html, label)?
		.select("a")?
		.filter_map(|name| name.text())
		.filter(|name| !name.is_empty() && name != "Updating")
		.collect();
	(!names.is_empty()).then_some(names)
}

fn parse_details(html: &Document, manga: &mut Manga) {
	if let Some(title) = html
		.select_first("div.detail_name > h1")
		.and_then(|title| title.text())
	{
		manga.title = title;
	}
	if let Some(cover) = html
		.select_first("div.detail_avatar > img")
		.and_then(|img| img.attr("abs:src"))
	{
		manga.cover = Some(cover);
	}
	manga.description = html
		.select_first("div.detail_reviewContent")
		.and_then(|description| description.text());
	manga.authors = info_names(html, "Author");
	manga.artists = info_names(html, "Artist");
	manga.tags = info_names(html, "Categories");
	manga.status = match info_value(html, "Status")
		.and_then(|status| status.text())
		.as_deref()
	{
		Some("On Going") => MangaStatus::Ongoing,
		Some("Completed") => MangaStatus::Completed,
		_ => MangaStatus::Unknown,
	};
	manga.url = Some(format!("{BASE_URL}/manhwa/{}", manga.key));
	manga.content_rating = ContentRating::NSFW;
	let has_tag = |name: &str| {
		manga
			.tags
			.as_ref()
			.is_some_and(|tags| tags.iter().any(|tag| tag == name))
	};
	manga.viewer = if has_tag("Doujinshi") {
		Viewer::RightToLeft
	} else {
		Viewer::Webtoon
	};
}

fn parse_chapters(html: &Document) -> Vec<Chapter> {
	html.select("div.chapter_box .item")
		.map(|items| {
			items
				.filter_map(|item| {
					let link = item.select_first("a")?;
					let url = link.attr("abs:href")?;
					let name = link.text()?;
					let chapter_number = name
						.strip_prefix("Chapter ")
						.and_then(|number| number.split([' ', ':']).next())
						.and_then(|number| number.parse::<f32>().ok());
					// names are usually only the number
					let title = match chapter_number {
						Some(_) => name.split_once([':']).map(|(_, title)| title.trim().into()),
						None => Some(name),
					};
					Some(Chapter {
						key: slugs(&url)?.1?.into(),
						title,
						chapter_number,
						date_uploaded: item
							.select_first("p")
							.and_then(|date| date.text())
							.and_then(|date| {
								parse_date(format!("{} 00:00", date.trim()), "dd-MM-yyyy HH:mm")
							}),
						url: Some(url),
						..Default::default()
					})
				})
				.collect()
		})
		.unwrap_or_default()
}

/// Page urls are in a script, as an array of strings in base64.
fn parse_pages(html: &Document) -> Option<Vec<Page>> {
	let script = html
		.select("script")?
		.filter_map(|script| {
			script
				.data()
				.filter(|data| !data.is_empty())
				.or_else(|| script.html())
		})
		.find(|script| script.contains("slides_p_path"))?;
	let list = script
		.split_once("slides_p_path")?
		.1
		.split_once('[')?
		.1
		.split_once(']')?
		.0;
	let pages = list
		.split(',')
		.map(|item| item.trim().trim_matches(['"', '\'']))
		.filter(|item| !item.is_empty())
		.filter_map(|item| String::from_utf8(STANDARD.decode(item).ok()?).ok())
		.map(|url| {
			let url = if url.starts_with('/') {
				format!("{BASE_URL}{url}")
			} else {
				url
			};
			Page {
				content: PageContent::url(url),
				..Default::default()
			}
		})
		.collect();
	Some(pages)
}

impl Source for Manga18Club {
	fn new() -> Self {
		Self
	}

	fn get_search_manga_list(
		&self,
		query: Option<String>,
		page: i32,
		filters: Vec<FilterValue>,
	) -> Result<MangaPageResult> {
		// the website doesn't support searching inside of a genre
		if let Some(query) = query.filter(|query| !query.is_empty()) {
			let query = encode_uri_component(query.trim());
			return get_entries(&format!("{BASE_URL}/list-manga/{page}?search={query}"));
		}
		let mut path = String::from("list-manga");
		let mut order = "";
		for filter in filters {
			match filter {
				FilterValue::Select { value, .. } if !value.is_empty() => {
					path = format!("manga-list/{value}");
				}
				FilterValue::Sort { index, .. } => {
					order = SORT_OPTIONS.get(index as usize).copied().unwrap_or("");
				}
				_ => {}
			}
		}
		let mut url = format!("{BASE_URL}/{path}/{page}");
		if !order.is_empty() {
			url.push_str("?order_by=");
			url.push_str(order);
		}
		get_entries(&url)
	}

	fn get_manga_update(
		&self,
		mut manga: Manga,
		needs_details: bool,
		needs_chapters: bool,
	) -> Result<Manga> {
		let html = get_html(&format!("{BASE_URL}/manhwa/{}", manga.key))?;
		if needs_details {
			parse_details(&html, &mut manga);
		}
		if needs_chapters {
			manga.chapters = Some(parse_chapters(&html));
		}
		Ok(manga)
	}

	fn get_page_list(&self, manga: Manga, chapter: Chapter) -> Result<Vec<Page>> {
		let html = get_html(&format!("{BASE_URL}/manhwa/{}/{}", manga.key, chapter.key))?;
		parse_pages(&html).ok_or_else(|| error!("Unable to find the pages of this chapter"))
	}
}

impl ListingProvider for Manga18Club {
	fn get_manga_list(&self, listing: Listing, page: i32) -> Result<MangaPageResult> {
		get_entries(&match listing.id.as_str() {
			"popular" => format!("{BASE_URL}/list-manga/{page}?order_by=views"),
			_ => format!("{BASE_URL}/list-manga/{page}"),
		})
	}
}

impl ImageRequestProvider for Manga18Club {
	fn get_image_request(&self, url: String, _context: Option<PageContext>) -> Result<Request> {
		Ok(Request::get(url)?.header("Referer", &format!("{BASE_URL}/")))
	}
}

impl DeepLinkHandler for Manga18Club {
	fn handle_deep_link(&self, url: String) -> Result<Option<DeepLinkResult>> {
		Ok(
			slugs(&url).map(|(manga_key, chapter_key)| match chapter_key {
				Some(key) => DeepLinkResult::Chapter {
					manga_key: manga_key.into(),
					key: key.into(),
				},
				None => DeepLinkResult::Manga {
					key: manga_key.into(),
				},
			}),
		)
	}
}

register_source!(
	Manga18Club,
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
	fn lists_and_search() {
		for id in ["latest", "popular"] {
			let listing = Listing {
				id: id.into(),
				..Default::default()
			};
			let first = Manga18Club.get_manga_list(listing.clone(), 1).unwrap();
			let second = Manga18Club.get_manga_list(listing, 2).unwrap();
			println!("{id}: {}", first.entries.len());
			assert!(first.entries.len() > 10 && first.has_next_page);
			assert!(first.entries.iter().all(|manga| manga.cover.is_some()));
			assert_ne!(first.entries[0].key, second.entries[0].key);
		}
		let title = "secret";
		let result = Manga18Club
			.get_search_manga_list(Some(title.into()), 1, vec![])
			.unwrap();
		println!("search: {}", result.entries.len());
		assert!(
			result
				.entries
				.iter()
				.any(|manga| manga.title.to_lowercase().contains(title))
		);
		let genre = FilterValue::Select {
			id: "genre".into(),
			value: "comedy".into(),
		};
		let result = Manga18Club
			.get_search_manga_list(None, 1, vec![genre])
			.unwrap();
		println!("genre: {}", result.entries.len());
		assert!(!result.entries.is_empty());
	}

	#[aidoku_test]
	fn details_chapters_and_pages() {
		let manga = Manga {
			key: "secret-class".into(),
			..Default::default()
		};
		let manga = Manga18Club.get_manga_update(manga, true, true).unwrap();
		assert_eq!(manga.status, MangaStatus::Ongoing);
		assert_eq!(manga.authors, Some(vec!["Wang Kang Cheol".into()]));
		assert!(manga.cover.is_some() && manga.description.is_some() && manga.tags.is_some());
		let chapters = manga.chapters.clone().unwrap();
		println!("{} chapters, first {:?}", chapters.len(), chapters[0]);
		assert!(chapters.len() > 100);
		assert!(
			chapters
				.iter()
				.all(|chapter| chapter.date_uploaded.is_some())
		);
		assert!(chapters[0].chapter_number > chapters.last().unwrap().chapter_number);

		let pages = Manga18Club
			.get_page_list(manga, chapters[0].clone())
			.unwrap();
		println!("{} pages, {:?}", pages.len(), pages[0].content);
		assert!(pages.len() > 1);
	}
}
