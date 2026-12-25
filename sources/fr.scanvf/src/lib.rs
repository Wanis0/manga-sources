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
use serde::Deserialize;

const BASE_URL: &str = "https://www.scan-vf.net";

struct ScanVf;

#[derive(Deserialize)]
struct SearchResult {
	suggestions: Vec<Suggestion>,
}

#[derive(Deserialize)]
struct Suggestion {
	value: String,
	data: String,
}

fn get_html(url: &str) -> Result<Document> {
	Ok(Request::get(url)?
		.header("Referer", &format!("{BASE_URL}/"))
		.html()?)
}

/// The slugs of the series and the chapter from a url, which are at the root of the site.
fn slugs(url: &str) -> Option<(&str, Option<&str>)> {
	let path = url.split_once("scan-vf.net/")?.1.split(['?', '#']).next()?;
	let mut slugs = path.split('/').filter(|slug| !slug.is_empty());
	Some((slugs.next()?, slugs.next()))
}

fn cover_url(slug: &str) -> String {
	format!("{BASE_URL}/uploads/manga/{slug}/cover/cover_250x350.jpg")
}

fn parse_entries(html: &Document, selector: &str) -> MangaPageResult {
	let mut entries: Vec<Manga> = Vec::new();
	for link in html.select(selector).into_iter().flatten() {
		let (Some(url), Some(title)) = (link.attr("href"), link.text()) else {
			continue;
		};
		// the latest list has an item for every chapter
		if let Some((slug, None)) = slugs(&url)
			&& !entries.iter().any(|entry| entry.key == slug)
		{
			entries.push(Manga {
				key: slug.into(),
				title,
				cover: Some(cover_url(slug)),
				..Default::default()
			});
		}
	}
	MangaPageResult {
		entries,
		has_next_page: html.select_first(".pagination a[rel=next]").is_some(),
	}
}

fn get_popular(page: i32) -> Result<MangaPageResult> {
	let html = get_html(&format!(
		"{BASE_URL}/filterList?page={page}&sortBy=views&asc=false"
	))?;
	Ok(parse_entries(&html, ".media-heading a"))
}

fn parse_details(html: &Document, manga: &mut Manga) {
	// the title is only in the alternative text of the cover
	if let Some(title) = html
		.select_first(".row img.img-responsive")
		.and_then(|img| img.attr("alt"))
		.filter(|title| !title.is_empty())
	{
		manga.title = title;
	}
	manga.cover = Some(cover_url(&manga.key));
	manga.description = html
		.select_first(".row .well p")
		.and_then(|description| description.text());
	manga.url = Some(format!("{BASE_URL}/{}", manga.key));
	manga.viewer = Viewer::RightToLeft;

	let (Some(labels), Some(values)) = (
		html.select(".dl-horizontal dt"),
		html.select(".dl-horizontal dt + dd"),
	) else {
		return;
	};
	for (label, value) in labels.zip(values) {
		let links = || -> Option<Vec<String>> {
			let names: Vec<String> = value.select("a")?.filter_map(|name| name.text()).collect();
			(!names.is_empty()).then_some(names)
		};
		match label.text().unwrap_or_default().trim() {
			"Statut" => {
				manga.status = match value.text().unwrap_or_default().trim() {
					"En cours" => MangaStatus::Ongoing,
					"Terminé" | "Complet" => MangaStatus::Completed,
					_ => MangaStatus::Unknown,
				}
			}
			"Auteur(s)" => manga.authors = links(),
			"Artiste(s)" => manga.artists = links(),
			"Catégories" => manga.tags = links(),
			"Type" => {
				let kind = value.text().unwrap_or_default().to_lowercase();
				if ["manhwa", "manhua", "webtoon"]
					.iter()
					.any(|name| kind.contains(name))
				{
					manga.viewer = Viewer::Webtoon;
				}
			}
			_ => {}
		}
	}
	let has_tag = |names: &[&str]| {
		manga
			.tags
			.iter()
			.flatten()
			.any(|tag| names.contains(&tag.to_lowercase().as_str()))
	};
	manga.content_rating = if has_tag(&["hentai", "adult", "smut"]) {
		ContentRating::NSFW
	} else if has_tag(&["ecchi", "mature"]) {
		ContentRating::Suggestive
	} else {
		ContentRating::Safe
	};
}

/// Removes the number from titles that only repeat it, e.g. "chapitre 1203 RAW" is "RAW".
fn clean_chapter_title(title: &str) -> Option<String> {
	let title = title.trim();
	let lowercase = title.to_lowercase();
	let rest = if let Some(rest) = lowercase.strip_prefix("chapitre ") {
		let number = rest.split(' ').next().unwrap_or_default();
		if number.parse::<f32>().is_ok() {
			// both have the same length, since the removed part is ascii
			title
				.get("chapitre ".len() + number.len()..)
				.unwrap_or_default()
		} else {
			title
		}
	} else {
		title
	};
	let rest = rest.trim().trim_start_matches([':', '-']).trim();
	(!rest.is_empty()).then(|| rest.into())
}

fn parse_chapter(element: &Element) -> Option<Chapter> {
	let link = element.select_first(".chapter-title-rtl a")?;
	let url = link.attr("href")?;
	let key = slugs(&url)?.1?;
	Some(Chapter {
		key: key.into(),
		title: element
			.select_first(".chapter-title-rtl em")
			.and_then(|title| title.text())
			.and_then(|title| clean_chapter_title(&title)),
		// the link is the name of the series followed by the number
		chapter_number: link
			.text()
			.and_then(|name| name.trim().rsplit(' ').next()?.parse().ok()),
		date_uploaded: element
			.select_first(".date-chapter-title-rtl")
			.and_then(|date| date.text())
			.and_then(|date| {
				parse_date(
					format!("{} 00:00", date.trim().replace('.', "")),
					"d MMM yyyy HH:mm",
				)
			}),
		url: Some(url),
		..Default::default()
	})
}

impl Source for ScanVf {
	fn new() -> Self {
		Self
	}

	fn get_search_manga_list(
		&self,
		query: Option<String>,
		page: i32,
		_filters: Vec<FilterValue>,
	) -> Result<MangaPageResult> {
		let Some(query) = query.filter(|query| !query.is_empty()) else {
			return get_popular(page);
		};
		let result = Request::get(format!(
			"{BASE_URL}/search?query={}",
			encode_uri_component(query)
		))?
		.header("Referer", &format!("{BASE_URL}/"))
		.json_owned::<SearchResult>()?;
		Ok(MangaPageResult {
			entries: result
				.suggestions
				.into_iter()
				.map(|suggestion| Manga {
					cover: Some(cover_url(&suggestion.data)),
					key: suggestion.data,
					title: suggestion.value,
					..Default::default()
				})
				.collect(),
			has_next_page: false,
		})
	}

	fn get_manga_update(
		&self,
		mut manga: Manga,
		needs_details: bool,
		needs_chapters: bool,
	) -> Result<Manga> {
		let html = get_html(&format!("{BASE_URL}/{}", manga.key))?;
		if needs_details {
			parse_details(&html, &mut manga);
		}
		if needs_chapters {
			manga.chapters = Some(
				html.select("ul.chapters > li")
					.map(|items| items.filter_map(|item| parse_chapter(&item)).collect())
					.unwrap_or_default(),
			);
		}
		Ok(manga)
	}

	fn get_page_list(&self, manga: Manga, chapter: Chapter) -> Result<Vec<Page>> {
		let html = get_html(&format!("{BASE_URL}/{}/{}", manga.key, chapter.key))?;
		Ok(html
			.select("#all > img")
			.map(|images| {
				images
					.filter_map(|image| {
						// there are spaces around the urls
						let url = image.attr("data-src").or_else(|| image.attr("src"))?;
						Some(Page {
							content: PageContent::url(url.trim()),
							..Default::default()
						})
					})
					.collect()
			})
			.unwrap_or_default())
	}
}

impl ListingProvider for ScanVf {
	fn get_manga_list(&self, listing: Listing, page: i32) -> Result<MangaPageResult> {
		if listing.id == "populaire" {
			return get_popular(page);
		}
		let html = get_html(&format!("{BASE_URL}/latest-release?page={page}"))?;
		Ok(parse_entries(&html, ".manga-heading a"))
	}
}

impl ImageRequestProvider for ScanVf {
	fn get_image_request(&self, url: String, _context: Option<PageContext>) -> Result<Request> {
		Ok(Request::get(url)?.header("Referer", &format!("{BASE_URL}/")))
	}
}

impl DeepLinkHandler for ScanVf {
	fn handle_deep_link(&self, url: String) -> Result<Option<DeepLinkResult>> {
		Ok(slugs(&url).map(|(series, chapter)| match chapter {
			Some(chapter) if chapter.starts_with("chapitre-") => DeepLinkResult::Chapter {
				manga_key: series.into(),
				key: chapter.into(),
			},
			_ => DeepLinkResult::Manga { key: series.into() },
		}))
	}
}

register_source!(
	ScanVf,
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
		for id in ["populaire", "recent"] {
			let listing = Listing {
				id: id.into(),
				..Default::default()
			};
			let result = ScanVf.get_manga_list(listing, 1).unwrap();
			println!("{id}: {} {}", result.entries.len(), result.has_next_page);
			assert!(result.entries.len() > 2);
			assert!(result.has_next_page);
			assert!(result.entries.iter().any(|manga| manga.key == "one_piece"));
		}
		let result = ScanVf
			.get_search_manga_list(Some("one".into()), 1, vec![])
			.unwrap();
		assert!(
			result
				.entries
				.iter()
				.any(|manga| manga.title == "One Punch Man")
		);
	}

	#[aidoku_test]
	fn details_chapters_and_pages() {
		let manga = Manga {
			key: "one_piece".into(),
			..Default::default()
		};
		let manga = ScanVf.get_manga_update(manga, true, true).unwrap();
		println!("{:?} {:?} {:?}", manga.title, manga.description, manga.tags);
		assert_eq!(manga.title, "One Piece");
		assert_eq!(manga.status, MangaStatus::Ongoing);
		assert_eq!(manga.authors, Some(vec!["Oda, Eiichiro".into()]));
		assert!(manga.description.is_some());
		let chapters = manga.chapters.clone().unwrap();
		println!("{} chapters, first {:?}", chapters.len(), &chapters[..2]);
		assert!(chapters.len() > 1000);
		let numbers = chapters
			.iter()
			.filter(|chapter| chapter.chapter_number.is_some())
			.count();
		let dates = chapters
			.iter()
			.filter(|chapter| chapter.date_uploaded.is_some())
			.count();
		println!("{numbers} numbers, {dates} dates");
		assert!(numbers > 1000 && dates > 1000);

		let pages = ScanVf.get_page_list(manga, chapters[1].clone()).unwrap();
		let PageContent::Url(url, _) = &pages[0].content else {
			panic!("not a url");
		};
		let request = ScanVf.get_image_request(url.clone(), None).unwrap();
		let status = request.send().unwrap().status_code();
		println!("{} pages, {url} {status}", pages.len());
		assert!(pages.len() > 10);
		assert_eq!(status, 200);
	}

	#[aidoku_test]
	fn chapter_titles() {
		assert_eq!(
			clean_chapter_title("chapitre 1203 RAW").as_deref(),
			Some("RAW")
		);
		assert_eq!(clean_chapter_title("Chapitre 12"), None);
		assert_eq!(
			clean_chapter_title("Je veux vivre").as_deref(),
			Some("Je veux vivre")
		);
	}
}
