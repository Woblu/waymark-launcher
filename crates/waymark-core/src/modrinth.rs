//! The Modrinth API.

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::content::{
    ContentHit, ContentKind, ContentPage, ContentSource, RunsOn, SearchCategory, SearchQuery, Sort,
};
use crate::error::Result;
use crate::lock::LoaderKind;
use crate::net::Net;

const API: &str = "https://api.modrinth.com/v2";

#[derive(Deserialize)]
struct SearchResponse {
    hits: Vec<Hit>,
    total_hits: u64,
}

#[derive(Deserialize)]
struct Hit {
    project_id: String,
    slug: Option<String>,
    title: String,
    description: String,
    #[serde(default)]
    author: String,
    #[serde(default)]
    downloads: u64,
    icon_url: Option<String>,
    featured_gallery: Option<String>,
    #[serde(default)]
    display_categories: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Project {
    pub id: String,
    #[serde(default)]
    pub slug: Option<String>,
    pub title: String,
    #[serde(default)]
    pub icon_url: Option<String>,
    #[serde(default)]
    pub client_side: Option<String>,
    #[serde(default)]
    pub server_side: Option<String>,
}

/// Everything the store's page says about a project.
#[derive(Clone, Debug, Deserialize)]
pub struct ProjectDetails {
    pub id: String,
    #[serde(default)]
    pub slug: Option<String>,
    #[serde(default)]
    pub project_type: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub categories: Vec<String>,
    #[serde(default)]
    pub additional_categories: Vec<String>,
    #[serde(default)]
    pub client_side: Option<String>,
    #[serde(default)]
    pub server_side: Option<String>,
    #[serde(default)]
    pub license: Option<License>,
    #[serde(default)]
    pub downloads: u64,
    #[serde(default)]
    pub followers: u64,
    #[serde(default)]
    pub icon_url: Option<String>,
    #[serde(default)]
    pub gallery: Vec<GalleryImage>,
    #[serde(default)]
    pub game_versions: Vec<String>,
    #[serde(default)]
    pub loaders: Vec<String>,
    #[serde(default)]
    pub published: Option<String>,
    #[serde(default)]
    pub updated: Option<String>,
    #[serde(default)]
    pub issues_url: Option<String>,
    #[serde(default)]
    pub source_url: Option<String>,
    #[serde(default)]
    pub wiki_url: Option<String>,
    #[serde(default)]
    pub discord_url: Option<String>,
    #[serde(default)]
    pub donation_urls: Option<Vec<Donation>>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct License {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub url: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct GalleryImage {
    pub url: String,
    #[serde(default)]
    pub raw_url: Option<String>,
    #[serde(default)]
    pub featured: bool,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub ordering: i64,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Donation {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub platform: String,
    pub url: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Member {
    #[serde(default)]
    pub role: String,
    pub user: User,
}

#[derive(Clone, Debug, Deserialize)]
pub struct User {
    pub username: String,
    #[serde(default)]
    pub avatar_url: Option<String>,
}

/// A row in a project's version list.
#[derive(Clone, Debug, Deserialize)]
pub struct VersionListing {
    pub id: String,
    #[serde(default)]
    pub name: String,
    pub version_number: String,
    #[serde(default)]
    pub version_type: String,
    pub date_published: String,
    #[serde(default)]
    pub downloads: u64,
    #[serde(default)]
    pub game_versions: Vec<String>,
    #[serde(default)]
    pub loaders: Vec<String>,
    #[serde(default)]
    pub files: Vec<VersionFile>,
}

#[derive(Deserialize)]
struct Changelog {
    #[serde(default)]
    changelog: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Version {
    pub id: String,
    pub project_id: String,
    pub version_number: String,
    #[serde(default)]
    pub version_type: String,
    pub date_published: String,
    pub files: Vec<VersionFile>,
    #[serde(default)]
    pub dependencies: Vec<Dependency>,
    #[serde(default)]
    pub game_versions: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VersionFile {
    pub url: String,
    pub filename: String,
    #[serde(default)]
    pub primary: bool,
    pub size: u64,
    pub hashes: FileHashes,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FileHashes {
    pub sha512: String,
    #[serde(default)]
    pub sha1: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Dependency {
    pub project_id: Option<String>,
    pub version_id: Option<String>,
    pub dependency_type: String,
}

impl Version {
    pub fn primary_file(&self) -> Option<&VersionFile> {
        self.files.iter().find(|f| f.primary).or(self.files.first())
    }

    /// Project ids this version can't run without.
    pub fn required_projects(&self) -> Vec<String> {
        self.dependencies
            .iter()
            .filter(|d| d.dependency_type == "required")
            .filter_map(|d| d.project_id.clone())
            .collect()
    }
}

/// Quilt runs Fabric mods, so its filter includes both. Cleanroom runs Forge's.
fn loader_filter(loader: LoaderKind) -> Vec<&'static str> {
    match loader {
        LoaderKind::Vanilla => Vec::new(),
        LoaderKind::Quilt => vec!["quilt", "fabric"],
        LoaderKind::Cleanroom => vec!["forge"],
        other => vec![other.slug()],
    }
}

fn kind_facet(kind: ContentKind) -> &'static str {
    match kind {
        ContentKind::Mod => "mod",
        ContentKind::Modpack => "modpack",
        ContentKind::ResourcePack => "resourcepack",
        ContentKind::Shader => "shader",
        ContentKind::DataPack => "datapack",
    }
}

/// The loader names a kind of content is published under, which for packs
/// have nothing to do with the instance's loader.
fn version_loaders(kind: ContentKind, loader: LoaderKind) -> Vec<&'static str> {
    match kind {
        ContentKind::Mod | ContentKind::Modpack => loader_filter(loader),
        ContentKind::ResourcePack => vec!["minecraft"],
        ContentKind::Shader => vec!["iris", "optifine", "canvas", "vanilla"],
        ContentKind::DataPack => vec!["datapack"],
    }
}

/// Search has nothing to rank by until there's text, so an empty search shows what's popular.
fn sort_index(sort: Sort, text: &str) -> &'static str {
    match sort {
        Sort::Relevance if text.is_empty() => "downloads",
        Sort::Relevance => "relevance",
        Sort::Downloads => "downloads",
        Sort::Follows => "follows",
        Sort::Newest => "newest",
        Sort::Updated => "updated",
    }
}

#[derive(Deserialize)]
struct CategoryTag {
    name: String,
    project_type: String,
    header: String,
}

/// Data packs are filed under mods here, so they share mod categories.
pub async fn categories(net: &Net, kind: ContentKind) -> Result<Vec<SearchCategory>> {
    let wanted = if kind == ContentKind::DataPack {
        "mod"
    } else {
        kind_facet(kind)
    };
    let tags: Vec<CategoryTag> = net.json(&format!("{API}/tag/category")).await?;
    // What a shader pack runs on is a loader here, which a search takes as a category.
    let runs_on = ["iris", "optifine", "canvas", "vanilla"]
        .into_iter()
        .filter(|_| kind == ContentKind::Shader)
        .map(|name| SearchCategory {
            id: name.to_string(),
            name: name.to_string(),
            group: "loader".to_string(),
        });
    let listed = tags
        .into_iter()
        .filter(|tag| tag.project_type == wanted)
        .map(|tag| SearchCategory {
            id: tag.name.clone(),
            name: tag.name,
            group: tag.header,
        });
    Ok(runs_on.chain(listed).collect())
}

/// The most projects one search leaves out by id, so its address stays a length
/// every server on the way accepts.
const MOST_HIDDEN: usize = 120;

/// What a search is narrowed to: every group has to match, by any one of its parts.
fn facets(query: &SearchQuery) -> serde_json::Value {
    let mut groups = vec![vec![format!("project_type:{}", kind_facet(query.kind))]];
    let any = |name: &str, values: &[String]| -> Vec<String> {
        values
            .iter()
            .map(|value| format!("{name}:{value}"))
            .collect()
    };
    groups.push(any("versions", &query.versions));
    for category in &query.categories {
        groups.push(vec![format!("categories:{category}")]);
    }
    for category in &query.excluded {
        groups.push(vec![format!("categories!={category}")]);
    }
    if matches!(query.kind, ContentKind::Mod | ContentKind::Modpack) {
        let mut names: Vec<String> = query
            .loaders
            .iter()
            .flat_map(|loader| loader_filter(*loader))
            .map(|name| format!("categories:{name}"))
            .collect();
        names.sort();
        names.dedup();
        groups.push(names);
        let sides = match query.side {
            Some(RunsOn::Client) => Some(("client_side", "server_side")),
            Some(RunsOn::Server) => Some(("server_side", "client_side")),
            None => None,
        };
        if let Some((here, there)) = sides {
            let either =
                |side: &str, needs: [&str; 2]| needs.map(|need| format!("{side}:{need}")).to_vec();
            groups.push(either(here, ["required", "optional"]));
            groups.push(either(there, ["optional", "unsupported"]));
        }
    }
    if query.open_source {
        groups.push(vec!["open_source:true".to_string()]);
    }
    for id in query.hidden.iter().take(MOST_HIDDEN) {
        groups.push(vec![format!("project_id!={id}")]);
    }
    groups.retain(|group| !group.is_empty());
    json!(groups)
}

pub async fn search(net: &Net, query: &SearchQuery) -> Result<ContentPage> {
    let response: SearchResponse = net
        .client()
        .get(format!("{API}/search"))
        .query(&[
            ("query", query.text.as_str()),
            ("facets", &facets(query).to_string()),
            ("index", sort_index(query.sort, &query.text)),
            ("offset", &query.offset.to_string()),
            ("limit", &query.limit.clamp(1, 100).to_string()),
        ])
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;

    Ok(ContentPage {
        total: response.total_hits,
        hits: response
            .hits
            .into_iter()
            .map(|hit| ContentHit {
                source: ContentSource::Modrinth,
                id: hit.project_id,
                slug: hit.slug.unwrap_or_default(),
                title: hit.title,
                summary: hit.description,
                author: hit.author,
                downloads: hit.downloads,
                icon: hit.icon_url,
                banner: hit.featured_gallery,
                kind: query.kind,
                categories: hit.display_categories,
            })
            .collect(),
    })
}

pub async fn project(net: &Net, id: &str) -> Result<Project> {
    net.json(&format!("{API}/project/{id}")).await
}

pub async fn details(net: &Net, id: &str) -> Result<ProjectDetails> {
    net.json(&format!("{API}/project/{id}")).await
}

pub async fn members(net: &Net, id: &str) -> Result<Vec<Member>> {
    net.json(&format!("{API}/project/{id}/members")).await
}

/// Every version of a project, optionally narrowed down. Changelogs are left
/// out because they make long lists several times bigger.
pub async fn version_listing(
    net: &Net,
    id: &str,
    minecraft: Option<&str>,
    loader: Option<&str>,
) -> Result<Vec<VersionListing>> {
    let mut parameters = vec![("include_changelog", "false".to_string())];
    if let Some(minecraft) = minecraft {
        parameters.push(("game_versions", json!([minecraft]).to_string()));
    }
    if let Some(loader) = loader {
        parameters.push(("loaders", json!([loader]).to_string()));
    }
    Ok(net
        .client()
        .get(format!("{API}/project/{id}/version"))
        .query(&parameters)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?)
}

pub async fn changelog(net: &Net, version: &str) -> Result<String> {
    let response: Changelog = net.json(&format!("{API}/version/{version}")).await?;
    Ok(response.changelog.unwrap_or_default())
}

/// Versions of a project that fit an instance, newest first.
pub async fn versions(
    net: &Net,
    id: &str,
    minecraft: &str,
    loader: LoaderKind,
    kind: ContentKind,
) -> Result<Vec<Version>> {
    let mut parameters = vec![("game_versions", json!([minecraft]).to_string())];
    let loaders = version_loaders(kind, loader);
    if !loaders.is_empty() {
        parameters.push(("loaders", json!(loaders).to_string()));
    }
    Ok(net
        .client()
        .get(format!("{API}/project/{id}/version"))
        .query(&parameters)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?)
}

/// Asks for the newest version of many files in one request, keyed by sha512.
///
/// A file only moves to something at least as finished as itself, so a full release
/// is never swapped for a beta, and someone on a beta keeps getting newer ones.
pub async fn latest_for_files(
    net: &Net,
    hashes: &[String],
    minecraft: &str,
    loader: LoaderKind,
    kind: ContentKind,
) -> Result<HashMap<String, Version>> {
    let installed = versions_for_files(net, hashes).await?;
    let mut latest = HashMap::new();
    for (channels, hashes) in by_channel(hashes, &installed) {
        latest.extend(latest_in(net, &hashes, minecraft, loader, kind, channels).await?);
    }
    Ok(latest)
}

/// Which kinds of version may replace one of this kind.
fn at_least_as_finished(version_type: &str) -> &'static [&'static str] {
    match version_type {
        "alpha" => &["release", "beta", "alpha"],
        "beta" => &["release", "beta"],
        _ => &["release"],
    }
}

/// Splits files by what may replace them, since one request can only ask for one set.
fn by_channel(
    hashes: &[String],
    installed: &HashMap<String, Version>,
) -> BTreeMap<&'static [&'static str], Vec<String>> {
    let mut groups: BTreeMap<_, Vec<String>> = BTreeMap::new();
    for hash in hashes {
        let kind = installed.get(hash).map_or("", |v| v.version_type.as_str());
        groups
            .entry(at_least_as_finished(kind))
            .or_default()
            .push(hash.clone());
    }
    groups
}

async fn latest_in(
    net: &Net,
    hashes: &[String],
    minecraft: &str,
    loader: LoaderKind,
    kind: ContentKind,
    channels: &[&str],
) -> Result<HashMap<String, Version>> {
    Ok(net
        .client()
        .post(format!("{API}/version_files/update"))
        .json(&json!({
            "hashes": hashes,
            "algorithm": "sha512",
            "loaders": version_loaders(kind, loader),
            "game_versions": [minecraft],
            "version_types": channels,
        }))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?)
}

/// Identifies files by hash. Files Modrinth doesn't know are left out.
pub async fn versions_for_files(net: &Net, hashes: &[String]) -> Result<HashMap<String, Version>> {
    identify(net, hashes, "sha512").await
}

/// The same lookup by SHA-1, which is the hash CurseForge gives for its files.
pub async fn versions_for_sha1(net: &Net, hashes: &[String]) -> Result<HashMap<String, Version>> {
    identify(net, hashes, "sha1").await
}

async fn identify(
    net: &Net,
    hashes: &[String],
    algorithm: &str,
) -> Result<HashMap<String, Version>> {
    Ok(net
        .client()
        .post(format!("{API}/version_files"))
        .json(&json!({ "hashes": hashes, "algorithm": algorithm }))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?)
}

/// Many projects in one request.
pub async fn projects(net: &Net, ids: &[String]) -> Result<Vec<Project>> {
    Ok(net
        .client()
        .get(format!("{API}/projects"))
        .query(&[("ids", json!(ids).to_string())])
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?)
}

/// Many projects' full details in one request.
pub async fn projects_in_full(net: &Net, ids: &[String]) -> Result<Vec<ProjectDetails>> {
    Ok(net
        .client()
        .get(format!("{API}/projects"))
        .query(&[("ids", json!(ids).to_string())])
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?)
}

/// Many versions in one request.
pub async fn versions_by_id(net: &Net, ids: &[String]) -> Result<Vec<Version>> {
    Ok(net
        .client()
        .get(format!("{API}/versions"))
        .query(&[("ids", json!(ids).to_string())])
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?)
}

/// The best version to install: the newest full release, or failing that the
/// newest of anything.
pub fn pick(versions: &[Version]) -> Option<&Version> {
    versions
        .iter()
        .find(|v| v.version_type == "release")
        .or(versions.first())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_search_narrows_to_every_group_by_any_of_its_parts() {
        let mut query = SearchQuery::new(ContentKind::Mod, "", 24);
        assert_eq!(facets(&query), json!([["project_type:mod"]]));

        query.versions = vec!["1.21.4".into(), "1.21.5".into()];
        query.loaders = vec![LoaderKind::Quilt, LoaderKind::Fabric];
        query.categories = vec!["magic".into(), "mobs".into()];
        query.excluded = vec!["library".into()];
        query.side = Some(RunsOn::Client);
        query.open_source = true;
        query.hidden = vec!["AANobbMI".into()];
        assert_eq!(
            facets(&query),
            json!([
                ["project_type:mod"],
                ["versions:1.21.4", "versions:1.21.5"],
                ["categories:magic"],
                ["categories:mobs"],
                ["categories!=library"],
                ["categories:fabric", "categories:quilt"],
                ["client_side:required", "client_side:optional"],
                ["server_side:optional", "server_side:unsupported"],
                ["open_source:true"],
                ["project_id!=AANobbMI"]
            ])
        );

        // A resource pack has no loader or side to narrow by.
        query.kind = ContentKind::ResourcePack;
        let text = facets(&query).to_string();
        assert!(!text.contains("fabric") && !text.contains("side"), "{text}");
    }

    fn version(id: &str, kind: &str) -> Version {
        Version {
            id: id.into(),
            project_id: "p".into(),
            version_number: id.into(),
            version_type: kind.into(),
            date_published: String::new(),
            files: Vec::new(),
            dependencies: Vec::new(),
            game_versions: Vec::new(),
        }
    }

    #[test]
    fn prefers_the_newest_full_release() {
        let versions = [
            version("3", "beta"),
            version("2", "release"),
            version("1", "release"),
        ];
        assert_eq!(pick(&versions).unwrap().id, "2");
    }

    #[test]
    fn falls_back_to_a_prerelease_when_there_is_nothing_else() {
        let versions = [version("3", "alpha"), version("2", "beta")];
        assert_eq!(pick(&versions).unwrap().id, "3");
    }

    #[test]
    fn an_update_is_never_less_finished_than_what_it_replaces() {
        let installed = HashMap::from([
            ("r".to_string(), version("1", "release")),
            ("b".to_string(), version("2", "beta")),
            ("a".to_string(), version("3", "alpha")),
        ]);
        let hashes = ["r", "b", "a", "unknown"].map(String::from);
        let groups = by_channel(&hashes, &installed);
        assert_eq!(groups[&["release"][..]], ["r", "unknown"]);
        assert_eq!(groups[&["release", "beta"][..]], ["b"]);
        assert_eq!(groups[&["release", "beta", "alpha"][..]], ["a"]);
    }

    /// Asks for updates to Mod Menu 17.0.1, a release that newer betas followed.
    #[tokio::test]
    #[ignore = "talks to Modrinth"]
    async fn live_a_release_is_not_updated_to_a_beta() {
        let net = Net::new().unwrap();
        for (id, beta_may_follow) in [("cLkYaVuL", false), ("j2vTurvl", true)] {
            let ours = &versions_by_id(&net, &[id.to_string()]).await.unwrap()[0];
            let hash = ours.primary_file().unwrap().hashes.sha512.clone();
            let latest = latest_for_files(
                &net,
                std::slice::from_ref(&hash),
                "1.21.11",
                LoaderKind::Fabric,
                ContentKind::Mod,
            )
            .await
            .unwrap();
            let found = &latest[&hash];
            assert!(found.date_published >= ours.date_published);
            assert!(beta_may_follow || found.version_type == "release");
        }
    }

    #[test]
    fn only_required_dependencies_are_pulled_in() {
        let mut v = version("1", "release");
        v.dependencies = vec![
            Dependency {
                project_id: Some("needed".into()),
                version_id: None,
                dependency_type: "required".into(),
            },
            Dependency {
                project_id: Some("nice".into()),
                version_id: None,
                dependency_type: "optional".into(),
            },
            Dependency {
                project_id: Some("bad".into()),
                version_id: None,
                dependency_type: "incompatible".into(),
            },
        ];
        assert_eq!(v.required_projects(), ["needed"]);
    }

    #[test]
    fn an_empty_search_shows_what_is_popular() {
        assert_eq!(sort_index(Sort::Relevance, ""), "downloads");
        assert_eq!(sort_index(Sort::Relevance, "sodium"), "relevance");
        assert_eq!(sort_index(Sort::Newest, ""), "newest");
    }

    #[test]
    fn packs_are_published_under_their_own_loaders() {
        assert_eq!(
            version_loaders(ContentKind::Mod, LoaderKind::Forge),
            ["forge"]
        );
        assert_eq!(
            version_loaders(ContentKind::ResourcePack, LoaderKind::Forge),
            ["minecraft"]
        );
        assert_eq!(
            version_loaders(ContentKind::DataPack, LoaderKind::Forge),
            ["datapack"]
        );
        assert!(version_loaders(ContentKind::Shader, LoaderKind::Forge).contains(&"iris"));
    }

    #[test]
    fn quilt_can_use_fabric_mods() {
        assert_eq!(loader_filter(LoaderKind::Quilt), ["quilt", "fabric"]);
        assert_eq!(loader_filter(LoaderKind::NeoForge), ["neoforge"]);
        assert!(loader_filter(LoaderKind::Vanilla).is_empty());
    }
}
