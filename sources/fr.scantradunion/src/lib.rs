#![no_std]
use aidoku::{
	Chapter, DeepLinkHandler, DeepLinkResult, FilterValue, Listing, ListingProvider, Manga,
	MangaPageResult, MangaStatus, Page, PageContent, Result, Source,
	alloc::{String, Vec, vec},
	helpers::uri::encode_uri_component,
	imports::{
		html::{Document, Element},
		net::Request,
		std::parse_date,
	},
	prelude::*,
};

const BASE_URL: &str = "https://scantrad-union.com";

struct ScantradUnion;

/// The slug that follows the given path in a url, e.g. "aiki" for "/manga/aiki/" and "manga".
fn slug<'a>(url: &'a str, path: &str) -> Option<&'a str> {
	let slug = url.split_once(&format!("/{path}/"))?.1;
	let slug = slug.split(['/', '?', '#']).next()?;
	(!slug.is_empty()).then_some(slug)
}

fn clean_title(title: &str) -> String {
	title
		.trim()
		.trim_start_matches("[Partenaire]")
		.trim()
		.into()
}

/// The covers have a version parameter that changes with every update of the site.
fn clean_cover(url: &str) -> String {
	url.split('?').next().unwrap_or(url).into()
}

fn text(element: &Element, selector: &str) -> Option<String> {
	element
		.select_first(selector)?
		.text()
		.filter(|text| !text.is_empty())
}

fn parse_entries(
	html: &Document,
	selector: &str,
	parse: impl Fn(&Element) -> Option<Manga>,
) -> MangaPageResult {
	let mut entries: Vec<Manga> = Vec::new();
	for element in html.select(selector).into_iter().flatten() {
		if let Some(manga) = parse(&element)
			&& !entries.iter().any(|entry| entry.key == manga.key)
		{
			entries.push(manga);
		}
	}
	MangaPageResult {
		entries,
		has_next_page: false,
	}
}

fn entry_from_link(element: &Element, link_selector: &str, cover_selector: &str) -> Option<Manga> {
	let link = element.select_first(link_selector)?;
	Some(Manga {
		key: slug(&link.attr("href")?, "manga")?.into(),
		title: clean_title(&link.text()?),
		cover: element
			.select_first(cover_selector)
			.and_then(|img| img.attr("abs:src"))
			.map(|url| clean_cover(&url)),
		..Default::default()
	})
}

/// Every project of the site, in alphabetical order.
fn get_projects() -> Result<MangaPageResult> {
	let html = Request::get(format!("{BASE_URL}/projets/"))?.html()?;
	Ok(parse_entries(&html, "a.index-top3-a", |link| {
		Some(Manga {
			key: slug(&link.attr("href")?, "manga")?.into(),
			title: clean_title(&text(link, ".index-top3-title")?),
			cover: link
				.select_first(".index-top3-bg")
				.and_then(|element| element.attr("style"))
				.and_then(|style| {
					let url = style.split_once("url('")?.1.split_once("')")?.0;
					Some(clean_cover(url))
				}),
			..Default::default()
		})
	}))
}

fn parse_details(html: &Document, manga: &mut Manga) {
	if let Some(title) = html
		.select_first(".projet-description h2")
		.and_then(|title| title.text())
	{
		manga.title = clean_title(&title);
	}
	if let Some(cover) = html
		.select_first(".projet-image img")
		.and_then(|img| img.attr("abs:src"))
	{
		manga.cover = Some(clean_cover(&cover));
	}
	manga.description = html
		.select_first(".sContent")
		.and_then(|description| description.text());
	manga.url = Some(format!("{BASE_URL}/manga/{}/", manga.key));

	let links = |kind: &str| -> Option<Vec<String>> {
		let names: Vec<String> = html
			.select(format!(".project-details a[href*='/{kind}/']"))?
			.filter_map(|link| link.text())
			.collect();
		(!names.is_empty()).then_some(names)
	};
	manga.authors = links("auteur");
	manga.tags = links("tag");

	// the status of the translation, after the ones of the original version
	manga.status = match html
		.select(".label.label-primary")
		.and_then(|mut labels| labels.nth(2))
		.and_then(|label| label.text())
		.unwrap_or_default()
		.to_lowercase()
		.trim()
	{
		"en cours" => MangaStatus::Ongoing,
		"terminé" => MangaStatus::Completed,
		"en pause" => MangaStatus::Hiatus,
		"abandonné" | "licencié" => MangaStatus::Cancelled,
		_ => MangaStatus::Unknown,
	};
}

fn parse_chapter(element: &Element) -> Option<Chapter> {
	// the first button downloads the chapter, and partners can use their own site
	let url = element
		.select("a.btnlel")?
		.filter_map(|link| link.attr("href"))
		.find(|url| url.contains("scantrad-union.com/read/"))?;
	// the key is only the part after the slug of the series, e.g. "chapter-554.00"
	let key = url
		.split_once("/read/")?
		.1
		.split('/')
		.nth(1)
		.filter(|key| !key.is_empty())?;
	let number = text(element, ".chapter-number")?;
	let date = element
		.select(".name-chapter > span")
		.and_then(|spans| spans.filter_map(|span| span.text()).next_back());
	let scanlators: Vec<String> = element
		.select("a.btnteam")
		.map(|teams| {
			teams
				.filter_map(|team| team.text())
				.filter(|team| !team.is_empty())
				.collect()
		})
		.unwrap_or_default();
	Some(Chapter {
		key: key.into(),
		title: text(element, ".chapter-name"),
		chapter_number: number.trim().trim_start_matches('#').trim().parse().ok(),
		date_uploaded: date
			.and_then(|date| parse_date(format!("{} 00:00", date.trim()), "dd-MM-yyyy HH:mm")),
		scanlators: (!scanlators.is_empty()).then_some(scanlators),
		url: Some(url),
		..Default::default()
	})
}

impl Source for ScantradUnion {
	fn new() -> Self {
		Self
	}

	fn get_search_manga_list(
		&self,
		query: Option<String>,
		_page: i32,
		_filters: Vec<FilterValue>,
	) -> Result<MangaPageResult> {
		let Some(query) = query.filter(|query| !query.is_empty()) else {
			return get_projects();
		};
		// the last parameter limits the search to the titles of the projects
		let html = Request::get(format!(
			"{BASE_URL}/?s={}&asp_active=1&p_asid=1&p_asp_data=YXNwX2dlbiU1QiU1RD10aXRsZSZjdXN0b21zZXQlNUIlNUQ9bWFuZ2E=",
			encode_uri_component(query)
		))?
		.html()?;
		Ok(parse_entries(&html, "article.post-outer", |element| {
			entry_from_link(element, "a.index-post-header-a", "img.wp-post-image")
		}))
	}

	fn get_manga_update(
		&self,
		mut manga: Manga,
		needs_details: bool,
		needs_chapters: bool,
	) -> Result<Manga> {
		let html = Request::get(format!("{BASE_URL}/manga/{}/", manga.key))?.html()?;
		if needs_details {
			parse_details(&html, &mut manga);
		}
		if needs_chapters {
			manga.chapters = Some(
				html.select(".links-projects li")
					.map(|items| items.filter_map(|item| parse_chapter(&item)).collect())
					.unwrap_or_default(),
			);
		}
		Ok(manga)
	}

	fn get_page_list(&self, manga: Manga, chapter: Chapter) -> Result<Vec<Page>> {
		let html = Request::get(format!(
			"{BASE_URL}/read/{}/{}/page-1/",
			manga.key, chapter.key
		))?
		.html()?;
		let mut urls: Vec<String> = vec![];
		for image in html.select("#webtoon a img").into_iter().flatten() {
			let url = image
				.attr("abs:data-src")
				.filter(|url| !url.is_empty())
				.or_else(|| image.attr("abs:src"));
			if let Some(url) = url
				&& !urls.contains(&url)
			{
				urls.push(url);
			}
		}
		Ok(urls
			.into_iter()
			.map(|url| Page {
				content: PageContent::url(url),
				..Default::default()
			})
			.collect())
	}
}

impl ListingProvider for ScantradUnion {
	fn get_manga_list(&self, listing: Listing, _page: i32) -> Result<MangaPageResult> {
		if listing.id == "projets" {
			return get_projects();
		}
		let html = Request::get(BASE_URL)?.html()?;
		Ok(parse_entries(&html, ".dernieresmaj .colonne", |element| {
			entry_from_link(element, "a.text-truncate", "img.attachment-thumbnail")
		}))
	}
}

impl DeepLinkHandler for ScantradUnion {
	fn handle_deep_link(&self, url: String) -> Result<Option<DeepLinkResult>> {
		Ok(slug(&url, "manga")
			.or_else(|| slug(&url, "read"))
			.map(|slug| DeepLinkResult::Manga { key: slug.into() }))
	}
}

register_source!(ScantradUnion, ListingProvider, DeepLinkHandler);

#[cfg(test)]
mod tests {
	use super::*;
	use aidoku_test::aidoku_test;

	#[aidoku_test]
	fn lists_and_search() {
		for id in ["recent", "projets"] {
			let listing = Listing {
				id: id.into(),
				..Default::default()
			};
			let result = ScantradUnion.get_manga_list(listing, 1).unwrap();
			println!(
				"{id}: {} {:?}",
				result.entries.len(),
				result.entries[0].cover
			);
			assert!(result.entries.len() > 5);
			assert!(result.entries.iter().all(|manga| !manga.title.is_empty()));
			assert!(result.entries.iter().any(|manga| manga.cover.is_some()));
		}
		let result = ScantradUnion
			.get_search_manga_list(Some("giant".into()), 1, vec![])
			.unwrap();
		assert!(
			result
				.entries
				.iter()
				.any(|manga| manga.key == "giant-killing")
		);
	}

	#[aidoku_test]
	fn details_chapters_and_pages() {
		let manga = Manga {
			key: "giant-killing".into(),
			..Default::default()
		};
		let manga = ScantradUnion.get_manga_update(manga, true, true).unwrap();
		assert_eq!(manga.title, "Giant Killing");
		assert_eq!(manga.status, MangaStatus::Ongoing);
		assert_eq!(manga.authors, Some(vec!["Tsunamoto Masaya".into()]));
		assert_eq!(manga.tags.as_ref().map(|tags| tags.len()), Some(3));
		let chapters = manga.chapters.clone().unwrap();
		println!("{} chapters, first {:?}", chapters.len(), chapters[0]);
		assert!(chapters.len() > 500);
		assert!(chapters[0].chapter_number.unwrap() >= 554.0);
		assert!(
			chapters
				.iter()
				.filter(|chapter| chapter.date_uploaded.is_some())
				.count() > 500
		);

		let pages = ScantradUnion
			.get_page_list(manga, chapters[0].clone())
			.unwrap();
		let PageContent::Url(url, _) = &pages[0].content else {
			panic!("not a url");
		};
		let status = Request::get(url).unwrap().send().unwrap().status_code();
		println!("{} pages, {url} {status}", pages.len());
		assert!(pages.len() > 10);
		assert_eq!(status, 200);
	}
}
