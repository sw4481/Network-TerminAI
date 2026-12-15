//! Anonymous public documentation transport. Never shares a service API client.
use crate::custom_integrations::import_openapi_documents;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    net::{IpAddr, SocketAddr},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

pub const MAX_SOURCE_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_TOTAL_BYTES: usize = 8 * 1024 * 1024;
const COLLECTION_TIME: Duration = Duration::from_secs(30);
pub type Progress = Arc<dyn Fn(Value) + Send + Sync>;

pub struct ImportedSources {
    pub documents: Vec<Value>,
    pub definition: Value,
}
pub struct PublicSources {
    policy: Option<Arc<super::discovery::NetworkPolicy>>,
    #[cfg(test)]
    fixture: Option<FixtureNetwork>,
}
impl PublicSources {
    pub(super) fn for_controller(jobs: &super::Jobs) -> Self {
        #[cfg(test)]
        if let Some(network) = jobs.0.lock().source_environment.clone() {
            return Self::fixture(network);
        }
        let _ = jobs;
        Self::new()
    }
}
/// Persist only sanitized request evidence before collection has a complete snapshot.
pub(super) fn pending_documents(inputs: &[Value]) -> Vec<Value> {
    pending_with_cache(inputs, &[])
}
pub(super) fn pending_with_cache(inputs: &[Value], trusted: &[Value]) -> Vec<Value> {
    inputs.iter().enumerate().map(|(index,input)|{
        if input.get("url").is_none() && trusted.iter().any(|snapshot|snapshot==input){return input.clone();}
        let mut document=if let Some(raw)=input["url"].as_str(){
            let uri=safe_url_label(raw);
            let error=checked_url(raw).err().unwrap_or_else(||"Public source has no complete fetched snapshot; explicitly refetch to retry.".into());
            json!({"name":format!("Public source {}",index+1),"text":"","original_url":uri,"source_collection_error":error,"source_provenance":[{"kind":"primary","original_url":uri,"source_uri":uri,"status":"requested","error":error}]})
        }else{json!({"name":input["name"].as_str().unwrap_or("Uploaded source"),"text":input["text"].as_str().unwrap_or("")})};
        if input["kind"]=="prose"{document["kind"]=json!("prose");}
        if input["kind"]=="discover"{document["kind"]=json!("discover");}
        document
    }).collect()
}
pub(super) fn primary_input_count(documents: &[Value], trusted: &[Value]) -> usize {
    documents
        .iter()
        .filter(|input| {
            !(input["kind"] == "discovery"
                && input.get("url").is_none()
                && trusted.iter().any(|snapshot| snapshot == *input))
        })
        .count()
}
pub(super) fn collection_error(documents: &[Value]) -> Option<String> {
    let errors = documents
        .iter()
        .filter_map(|d| d["source_collection_error"].as_str())
        .collect::<Vec<_>>();
    (!errors.is_empty()).then(|| errors.join("; "))
}
#[cfg(test)]
pub(crate) fn set_controller_environment(
    state: &crate::commands::AppState,
    network: FixtureNetwork,
) {
    state.integration_builder_jobs.0.lock().source_environment = Some(network);
}
impl Default for PublicSources {
    fn default() -> Self {
        Self::new()
    }
}
impl PublicSources {
    pub fn new() -> Self {
        Self {
            policy: None,
            #[cfg(test)]
            fixture: None,
        }
    }
    #[cfg(test)]
    pub(crate) fn fixture(network: FixtureNetwork) -> Self {
        Self {
            policy: None,
            fixture: Some(network),
        }
    }
    pub(super) fn with_policy(mut self, policy: super::discovery::NetworkPolicy) -> Self {
        self.policy = Some(Arc::new(policy));
        self
    }

    pub async fn import(
        &self,
        documents: Vec<Value>,
        cancelled: &AtomicBool,
    ) -> Result<ImportedSources, String> {
        let documents = self.collect(documents, cancelled, None).await?;
        let definition = import_cached(&documents)?;
        Ok(ImportedSources {
            documents,
            definition,
        })
    }
    pub async fn collect(
        &self,
        documents: Vec<Value>,
        cancelled: &AtomicBool,
        progress: Option<Progress>,
    ) -> Result<Vec<Value>, String> {
        self.collect_with_cache(documents, cancelled, progress, &[])
            .await
    }
    pub(super) async fn collect_with_cache(
        &self,
        documents: Vec<Value>,
        cancelled: &AtomicBool,
        progress: Option<Progress>,
        trusted: &[Value],
    ) -> Result<Vec<Value>, String> {
        self.collect_inner(documents, cancelled, progress, trusted, None, None)
            .await
    }
    pub(super) async fn collect_for_builder(
        &self,
        documents: Vec<Value>,
        owner: &super::Job,
        progress: Option<Progress>,
        trusted: &[Value],
        snapshots: &mut Vec<Value>,
    ) -> Result<Vec<Value>, String> {
        self.collect_inner(
            documents,
            &owner.cancelled,
            progress,
            trusted,
            Some(owner),
            Some(snapshots),
        )
        .await
    }
    async fn collect_inner(
        &self,
        documents: Vec<Value>,
        cancelled: &AtomicBool,
        progress: Option<Progress>,
        trusted: &[Value],
        owner: Option<&super::Job>,
        mut snapshots: Option<&mut Vec<Value>>,
    ) -> Result<Vec<Value>, String> {
        if documents.is_empty()
            || documents.len() > 24
            || primary_input_count(&documents, trusted) > 16
        {
            return Err("Supply 1–16 primary structured sources; coverage is incomplete".into());
        }
        let discovering = owner.is_some() && documents.iter().any(|d| d["kind"] == "discover");
        let deadline = Instant::now()
            + if discovering {
                super::discovery::DEADLINE
            } else {
                COLLECTION_TIME
            };
        let mut output = Vec::new();
        let mut decoded = 0usize;
        let mut decisions = 0usize;
        let mut visited = std::collections::HashSet::<String>::new();
        let mut visited_ids = Vec::<String>::new();
        let mut counted_references = std::collections::HashSet::new();
        let mut queue = documents
            .into_iter()
            .enumerate()
            .map(|(index, input)| (index, input, true))
            .collect::<std::collections::VecDeque<_>>();
        while let Some((index, input, explicit_seed)) = queue.pop_front() {
            if input.get("url").is_none() && trusted.iter().any(|snapshot| snapshot == &input) {
                decoded = decoded.saturating_add(if input["kind"] == "discovery" {
                    input["raw_bytes"].as_u64().unwrap_or(0) as usize
                } else {
                    input["text"].as_str().map_or(0, str::len)
                });
                for reference in input["reference_documents"]
                    .as_array()
                    .into_iter()
                    .flatten()
                {
                    if counted_references.insert((
                        reference["source_uri"].as_str().unwrap_or("").to_owned(),
                        reference["hash"].as_str().unwrap_or("").to_owned(),
                    )) {
                        decoded =
                            decoded.saturating_add(reference["text"].as_str().map_or(0, str::len));
                    }
                }
                if decoded > MAX_TOTAL_BYTES {
                    let mut failed = json!({"name":input["name"],"text":""});
                    source_error(
                        &mut failed,
                        "Cached source dataset exceeds 8 MiB; coverage is incomplete",
                    );
                    output.push(failed);
                } else {
                    output.push(input);
                }
                continue;
            }
            if input.get("url").is_none()
                && [
                    "source_uri",
                    "hash",
                    "reference_documents",
                    "source_provenance",
                ]
                .iter()
                .any(|key| input.get(*key).is_some())
            {
                output.push(json!({"name":input["name"].as_str().unwrap_or("Source snapshot"),"text":"","source_collection_error":"Cached source metadata does not match a saved native snapshot. Explicitly refetch its HTTPS URL or upload plain structured documentation."}));
                continue;
            }
            let Some(raw) = input.get("url").and_then(Value::as_str) else {
                let name = input["name"]
                    .as_str()
                    .filter(|s| !s.is_empty() && s.len() <= 256)
                    .unwrap_or("Uploaded source");
                let text = input["text"].as_str().unwrap_or("");
                decoded = decoded.saturating_add(text.len());
                let mut doc = json!({"name":name,"text":text});
                if input["kind"] == "prose" {
                    doc["kind"] = json!("prose");
                }
                if text.len() > MAX_SOURCE_BYTES || decoded > MAX_TOTAL_BYTES {
                    doc["source_collection_error"] =
                        json!("Structured source byte limit exceeded; coverage is incomplete");
                    doc["text"] = json!("");
                }
                output.push(doc);
                continue;
            };
            let safe = safe_url_label(raw);
            let mut provenance = Vec::new();
            let result = match checked_url(raw) {
                Ok(url) if !cancelled.load(Ordering::Acquire) => {
                    let fetched = self.fetch(
                        url,
                        cancelled,
                        &mut decoded,
                        &mut provenance,
                        deadline,
                        SourceKind::Primary(explicit_seed),
                        input["kind"] == "prose"
                            || (input["kind"] == "discover" && owner.is_some()),
                    );
                    tokio::select! {
                        biased;
                        _=cancelled_signal(cancelled)=>Err("Public source collection cancelled; coverage is incomplete".into()),
                        result=tokio::time::timeout_at(tokio::time::Instant::from_std(deadline),fetched)=>result.unwrap_or_else(|_|Err("Public source collection exceeded its time limit; coverage is incomplete".into())),
                    }
                }
                Ok(_) => Err("Public source collection cancelled; coverage is incomplete".into()),
                Err(error) => Err(error),
            };
            let mut doc = match result {
                Ok(loaded) => {
                    json!({"name":format!("Public source {}",index+1),"text":loaded.text,"source_uri":loaded.uri,"original_url":safe,"hash":loaded.hash,"source_provenance":provenance})
                }
                Err(error) => {
                    if provenance.is_empty() {
                        provenance.push(json!({"kind":"primary","original_url":safe,"source_uri":safe,"status":"blocked","error":error}));
                    } else if let Some(last) = provenance.last_mut() {
                        if last["status"] != "loaded" {
                            last["status"] = json!("failed");
                            last["error"] = json!(error);
                        }
                    }
                    json!({"name":format!("Public source {}",index+1),"text":"","original_url":safe,"source_collection_error":error,"source_provenance":provenance})
                }
            };
            if input["kind"] == "prose" {
                doc["kind"] = json!("prose");
            }
            if input["kind"] == "discover" {
                doc["kind"] = json!("discover");
                if let Some(owner) = owner.filter(|_| doc["source_collection_error"].is_null()) {
                    let text = doc["text"].as_str().unwrap_or("").to_owned();
                    match super::discovery::structured(&text) {
                        Ok(true) => {
                            doc.as_object_mut().unwrap().remove("kind");
                            doc["discovered_contract"] = json!(true);
                        }
                        Ok(false) => {
                            let uri = doc["source_uri"].as_str().unwrap_or("").to_owned();
                            visited.insert(uri.clone());
                            let page = super::discovery::navigation(
                                &text,
                                &uri,
                                doc["hash"].as_str().unwrap_or(""),
                                &visited,
                                self.policy.as_deref(),
                            );
                            match page {
                                Ok(mut page) => {
                                    page["name"] = json!(format!(
                                        "Discovered documentation {}",
                                        visited_ids.len() + 1
                                    ));
                                    page["original_url"] = doc["original_url"].clone();
                                    page["raw_bytes"] = json!(text.len());
                                    page["snapshot_kind"] =
                                        json!("bounded_navigation_not_exact_replay");
                                    for event in doc["source_provenance"]
                                        .as_array_mut()
                                        .into_iter()
                                        .flatten()
                                    {
                                        event["kind"] = json!("discovery");
                                    }
                                    page["source_provenance"] = doc["source_provenance"].clone();
                                    visited_ids
                                        .push(page["source_id"].as_str().unwrap().to_owned());
                                    output.push(page);
                                    if let Some(saved) = snapshots.as_deref_mut() {
                                        *saved = output.clone();
                                    }
                                    let decision = if decisions >= super::discovery::MAX_DECISIONS {
                                        Err("Documentation discovery reached eight model decisions; supply a complete specification. Coverage is incomplete".into())
                                    } else {
                                        decisions += 1;
                                        if let Some(progress) = &progress {
                                            progress(
                                                json!({"stage":"discovering_documents","decisions":decisions,"primary_documents":output.iter().filter(|d|d["evidence_kind"]!="navigation_only").count(),"decoded_bytes":decoded}),
                                            );
                                        }
                                        super::discovery::decide(
                                            owner,
                                            output.last().unwrap(),
                                            &visited_ids,
                                            deadline,
                                        )
                                        .await
                                    };
                                    let last = output.last_mut().unwrap();
                                    match decision {
                                        Ok(decision) => {
                                            last["discovery_decision"] = decision.clone();
                                            if decision["action"] == "follow" {
                                                let target = last["links"]
                                                    .as_array()
                                                    .unwrap()
                                                    .iter()
                                                    .find(|link| {
                                                        link["link_id"] == decision["link_id"]
                                                    })
                                                    .unwrap()["url"]
                                                    .clone();
                                                queue.push_front((
                                                    index,
                                                    json!({"url":target,"kind":"discover"}),
                                                    false,
                                                ));
                                            } else {
                                                last["discovery_questions"] =
                                                    decision["questions"].clone();
                                                source_error(last,"Documentation discovery stopped without a complete OpenAPI/Swagger specification; coverage is incomplete");
                                            }
                                        }
                                        Err(error) => source_error(last, &error),
                                    }
                                    if let Some(saved) = snapshots.as_deref_mut() {
                                        *saved = output.clone();
                                    }
                                    continue;
                                }
                                Err(error) => source_error(&mut doc, &error),
                            }
                        }
                        Err(error) => source_error(&mut doc, &error),
                    }
                }
            }
            output.push(doc);
            if let Some(saved) = snapshots.as_deref_mut() {
                *saved = output.clone();
            }
            if let Some(progress) = &progress {
                progress(
                    json!({"primary_documents":output.len(),"reference_documents":0,"decoded_bytes":decoded}),
                );
            }
        }
        self.collect_references(
            &mut output,
            cancelled,
            &mut decoded,
            deadline,
            progress.as_ref(),
        )
        .await;
        Ok(output)
    }
    async fn collect_references(
        &self,
        documents: &mut [Value],
        cancelled: &AtomicBool,
        decoded: &mut usize,
        deadline: Instant,
        progress: Option<&Progress>,
    ) {
        use super::super::importer::{reference_location, reference_targets};
        let mut resources = std::collections::HashMap::<String, Arc<ParsedSource>>::new();
        let mut queue = std::collections::VecDeque::new();
        let mut references = Vec::new();
        let mut provenance = Vec::new();
        let cached = documents
            .iter()
            .flat_map(|doc| {
                doc["reference_documents"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .cloned()
            })
            .collect::<Vec<_>>();
        for doc in cached {
            if references.iter().any(|old: &Value| {
                old["source_uri"] == doc["source_uri"] && old["hash"] == doc["hash"]
            }) {
                continue;
            }
            let text = doc["text"].as_str().unwrap_or("").to_owned();
            if let Ok(Ok(value)) = tokio::task::spawn_blocking(move || {
                crate::telemetry::definition::parse_document_with_limit::<Value>(
                    &text,
                    MAX_SOURCE_BYTES,
                )
            })
            .await
            {
                let parsed = Arc::new(ParsedSource {
                    document: value,
                    uri: doc["source_uri"].as_str().map(str::to_owned),
                });
                for alias in source_aliases(&doc) {
                    resources.insert(alias, parsed.clone());
                }
                references.push(doc);
            }
        }
        for doc in documents.iter_mut() {
            if let Some(map) = doc.as_object_mut() {
                map.remove("reference_documents");
            }
        }
        for (owner, doc) in documents.iter_mut().enumerate() {
            if doc["source_collection_error"].is_string()
                || doc["kind"] == "prose"
                || doc["kind"] == "discovery"
            {
                continue;
            }
            let text = doc["text"].as_str().unwrap_or("").to_owned();
            let parsed = tokio::task::spawn_blocking(move || {
                crate::telemetry::definition::parse_document_with_limit::<Value>(
                    &text,
                    MAX_SOURCE_BYTES,
                )
            })
            .await;
            let Ok(Ok(value)) = parsed else { continue }; // Primary syntax diagnostics come from the canonical importer.
            if !value["openapi"]
                .as_str()
                .is_some_and(|v| v.starts_with("3."))
                && value["swagger"] != "2.0"
            {
                continue;
            }
            let parsed = Arc::new(ParsedSource {
                document: value,
                uri: doc["source_uri"].as_str().map(str::to_owned),
            });
            for alias in source_aliases(doc) {
                resources.insert(alias, parsed.clone());
            }
            queue.push_back(ScanSource {
                parsed,
                pointer: None,
                depth: 0,
                ancestors: Vec::new(),
                owner,
            });
        }
        let mut seen_edges = std::collections::HashSet::new();
        let mut seen_targets = std::collections::HashSet::new();
        while let Some(scan) = queue.pop_front() {
            if cancelled.load(Ordering::Acquire) {
                source_error(
                    &mut documents[scan.owner],
                    "Public source reference collection cancelled; coverage is incomplete",
                );
                break;
            }
            if Instant::now() > deadline {
                source_error(
                    &mut documents[scan.owner],
                    "Public reference time limit reached; coverage is incomplete",
                );
                break;
            }
            let target = scan
                .pointer
                .as_ref()
                .map(|(pointer, position)| (pointer.as_str(), *position));
            let edges = match reference_targets(&scan.parsed.document, target) {
                Ok(edges) => edges,
                Err(error) => {
                    source_error(&mut documents[scan.owner], &error);
                    continue;
                }
            };
            for edge in edges {
                let (uri, pointer) =
                    match reference_location(scan.parsed.uri.as_deref(), &edge.reference) {
                        Ok(location) => location,
                        Err(error) => {
                            source_error(&mut documents[scan.owner], &error);
                            continue;
                        }
                    };
                let unique = format!(
                    "{}|{}#{pointer}|{:?}",
                    scan.parsed.uri.as_deref().unwrap_or("uploaded-primary"),
                    uri,
                    edge.position
                );
                if !seen_edges.insert(unique) {
                    continue;
                }
                if seen_edges.len() > 256 || scan.depth >= 16 {
                    source_error(&mut documents[scan.owner],"Public external reference edge/depth limit reached; coverage is incomplete");
                    continue;
                }
                let url = match checked_url(&uri) {
                    Ok(url) => url,
                    Err(error) => {
                        source_error(&mut documents[scan.owner], &error);
                        provenance.push(json!({"kind":"reference","original_url":safe_url_label(&uri),"source_uri":safe_url_label(&uri),"status":"blocked","error":error}));
                        continue;
                    }
                };
                if !resources.contains_key(&uri) {
                    if references.len() >= 16 {
                        source_error(&mut documents[scan.owner],"Public import exceeds sixteen additional reference documents; coverage is incomplete");
                        continue;
                    }
                    let mut events = Vec::new();
                    let fetched = self.fetch(
                        url,
                        cancelled,
                        decoded,
                        &mut events,
                        deadline,
                        SourceKind::Reference,
                        false,
                    );
                    let result = tokio::select! {biased;_=cancelled_signal(cancelled)=>Err("Public reference collection cancelled; coverage is incomplete".into()),result=tokio::time::timeout_at(tokio::time::Instant::from_std(deadline),fetched)=>result.unwrap_or_else(|_|Err("Public reference collection exceeded 30 seconds; coverage is incomplete".into()))};
                    match result {
                        Ok(loaded) => {
                            let text = loaded.text.clone();
                            match tokio::task::spawn_blocking(move || {
                                crate::telemetry::definition::parse_document_with_limit::<Value>(
                                    &text,
                                    MAX_SOURCE_BYTES,
                                )
                            })
                            .await
                            {
                                Ok(Ok(value)) => {
                                    let doc = json!({"source_uri":loaded.uri,"original_url":uri,"text":loaded.text,"hash":loaded.hash,"reference_only":true,"contains_openapi":value.get("openapi").is_some()||value.get("swagger").is_some(),"source_provenance":events});
                                    let parsed = Arc::new(ParsedSource {
                                        document: value,
                                        uri: doc["source_uri"].as_str().map(str::to_owned),
                                    });
                                    for alias in source_aliases(&doc) {
                                        resources.insert(alias, parsed.clone());
                                    }
                                    references.push(doc);
                                }
                                _ => {
                                    source_error(&mut documents[scan.owner],"Referenced source is not bounded JSON/YAML; coverage is incomplete");
                                    if let Some(event) = events.last_mut() {
                                        event["status"] = json!("failed");
                                        event["error"] = json!("Reference document parse failed");
                                    }
                                }
                            }
                        }
                        Err(error) => {
                            source_error(&mut documents[scan.owner], &error);
                            if let Some(event) = events.last_mut() {
                                event["status"] = json!("failed");
                                event["error"] = json!(error);
                            }
                        }
                    }
                    provenance.extend(events);
                    if let Some(progress) = progress {
                        progress(
                            json!({"primary_documents":documents.len(),"reference_documents":references.len(),"decoded_bytes":decoded}),
                        );
                    }
                }
                let Some(parsed) = resources.get(&uri).cloned() else {
                    continue;
                };
                let key = format!(
                    "{}#{pointer}|{:?}",
                    parsed.uri.as_deref().unwrap_or(&uri),
                    edge.position
                );
                if scan.ancestors.contains(&key) {
                    source_error(
                        &mut documents[scan.owner],
                        "Cyclic external reference closure; coverage is incomplete",
                    );
                    continue;
                }
                if !seen_targets.insert(key.clone()) {
                    continue;
                }
                let mut ancestors = scan.ancestors.clone();
                ancestors.push(key);
                queue.push_back(ScanSource {
                    parsed,
                    pointer: Some((pointer, edge.position)),
                    depth: scan.depth + 1,
                    ancestors,
                    owner: scan.owner,
                });
            }
        }
        if let Some(first) = documents
            .iter_mut()
            .find(|document| document["kind"] != "prose" && document["kind"] != "discovery")
        {
            if !references.is_empty() {
                first["reference_documents"] = json!(references);
            }
            if !provenance.is_empty() {
                if !first["source_provenance"].is_array() {
                    first["source_provenance"] = json!([]);
                }
                first["source_provenance"]
                    .as_array_mut()
                    .unwrap()
                    .extend(provenance);
            }
        }
    }
    async fn resolve(&self, url: &url::Url) -> Result<Vec<SocketAddr>, String> {
        let port = url
            .port_or_known_default()
            .ok_or("Invalid public HTTPS port")?;
        let host = url.host_str().ok_or("Public HTTPS source needs a host")?;
        let ips = match url.host().ok_or("Public HTTPS source needs a host")? {
            url::Host::Ipv4(ip) => vec![IpAddr::V4(ip)],
            url::Host::Ipv6(ip) => vec![IpAddr::V6(ip)],
            url::Host::Domain(_) => {
                #[cfg(test)]
                if let Some(fixture) = &self.fixture {
                    let mut answers = fixture.answers.lock();
                    let sequence = answers
                        .get_mut(host)
                        .ok_or("Controlled external resolver has no answer")?;
                    let answer = sequence
                        .first()
                        .cloned()
                        .ok_or("Public source DNS returned no addresses")?;
                    if sequence.len() > 1 {
                        sequence.remove(0);
                    }
                    return checked_addresses(answer, port);
                }
                tokio::time::timeout(
                    Duration::from_secs(5),
                    tokio::net::lookup_host((host, port)),
                )
                .await
                .map_err(|_| "Public source DNS lookup timed out")?
                .map_err(|_| "Public source DNS lookup failed")?
                .take(17)
                .map(|a| a.ip())
                .collect()
            }
        };
        checked_addresses(ips, port)
    }
    async fn fetch(
        &self,
        mut url: url::Url,
        cancelled: &AtomicBool,
        decoded: &mut usize,
        provenance: &mut Vec<Value>,
        deadline: Instant,
        kind: SourceKind,
        allow_prose: bool,
    ) -> Result<Loaded, String> {
        let original = url.to_string();
        let mut redirects = Vec::<String>::new();
        for hop in 0..=5 {
            if cancelled.load(Ordering::Acquire) {
                return Err("Public source collection cancelled; coverage is incomplete".into());
            }
            if Instant::now() > deadline {
                return Err(
                    "Public source collection time limit reached; coverage is incomplete".into(),
                );
            }
            if redirects.iter().any(|seen| seen == url.as_str()) {
                return Err("Public source redirect loop; coverage is incomplete".into());
            }
            checked_url(url.as_str())?;
            if let Some(policy) = &self.policy {
                policy.authorize(&url, matches!(kind, SourceKind::Primary(true)) && hop == 0)?;
            }
            provenance.push(json!({"kind":if matches!(kind,SourceKind::Reference) {"reference"} else {"primary"},"original_url":original,"source_uri":url.as_str(),"status":"requested","redirects":redirects}));
            let event = provenance.len() - 1;
            let pins = self.resolve(&url).await?;
            let dial = pins.clone();
            #[cfg(test)]
            let dial = {
                let mut dial = dial;
                if let Some(fixture) = &self.fixture {
                    for endpoint in &mut dial {
                        endpoint.set_ip(
                            *fixture
                                .dial
                                .get(&endpoint.ip())
                                .ok_or("Controlled external dial route is missing")?,
                        );
                    }
                    provenance[event]["external_environment"] = json!("controlled-test-fixture");
                }
                dial
            };
            let mut builder = reqwest::Client::builder()
                .use_rustls_tls()
                .https_only(true)
                .redirect(reqwest::redirect::Policy::none())
                .no_proxy()
                .cookie_store(false)
                .referer(false)
                .connect_timeout(Duration::from_secs(5))
                .timeout(Duration::from_secs(10))
                .pool_max_idle_per_host(0)
                .user_agent("api-spec-import/1.0");
            #[cfg(test)]
            if let Some(root) = self.fixture.as_ref().and_then(|f| f.root.as_ref()) {
                builder = builder.add_root_certificate(
                    reqwest::Certificate::from_pem(root)
                        .map_err(|_| "Invalid controlled TLS root")?,
                );
            }
            if let Some(url::Host::Domain(host)) = url.host() {
                builder = builder.resolve_to_addrs(host, &dial);
            }
            let client = builder
                .build()
                .map_err(|_| "Could not initialize isolated public HTTPS transport")?;
            if let Some(policy) = &self.policy {
                policy.authorize(&url, matches!(kind, SourceKind::Primary(true)) && hop == 0)?;
            }
            let mut response=client.get(url.clone()).header(reqwest::header::ACCEPT,"application/json, application/yaml, text/yaml, text/plain;q=0.9").send().await.map_err(|_|"Public HTTPS connection/TLS validation failed; export and upload the structured specification instead")?;
            let peer = response
                .remote_addr()
                .ok_or("Public HTTPS peer address unavailable")?;
            if !dial.contains(&peer) {
                return Err("Public source connection did not match its validated address pins; coverage is incomplete".into());
            }
            provenance[event]["pinned_addresses"] =
                json!(pins.iter().map(ToString::to_string).collect::<Vec<_>>());
            provenance[event]["connected_address"] = json!(peer.to_string());
            if response.status().is_redirection() {
                if hop == 5 {
                    return Err(
                        "Public source exceeds five redirects; coverage is incomplete".into(),
                    );
                }
                if ![301, 302, 303, 307, 308].contains(&response.status().as_u16()) {
                    return Err(
                        "Unsupported public source redirect; upload the structured specification"
                            .into(),
                    );
                }
                let location = response
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .and_then(|v| v.to_str().ok())
                    .ok_or("Public source redirect has no valid location")?;
                let target = url
                    .join(location)
                    .map_err(|_| "Public source redirect URL is invalid")?;
                provenance[event]["status"] = json!("redirect");
                provenance[event]["redirect_to"] = json!(safe_url_label(target.as_str()));
                checked_url(target.as_str())?;
                redirects.push(url.to_string());
                url = target;
                continue;
            }
            if [401, 403].contains(&response.status().as_u16()) {
                return Err("This source requires authentication. Export/upload its OpenAPI JSON/YAML; saved API credentials and browser login are never used for public documentation".into());
            }
            if !response.status().is_success() {
                return Err(format!("Public documentation returned HTTP {}; export/upload the structured specification",response.status().as_u16()));
            }
            if !allow_prose
                && response
                    .headers()
                    .get(reqwest::header::CONTENT_TYPE)
                    .and_then(|v| v.to_str().ok())
                    .is_some_and(|v| v.to_ascii_lowercase().contains("text/html"))
            {
                return Err("This URL is an HTML/login page, not a structured specification. Supply a public OpenAPI JSON/YAML download URL or export/upload it".into());
            }
            let mut body = Vec::new();
            while let Some(chunk) = response.chunk().await.map_err(|_| {
                "Public source response was incomplete; no partial document was accepted"
            })? {
                *decoded = decoded.saturating_add(chunk.len());
                if body.len().saturating_add(chunk.len()) > MAX_SOURCE_BYTES
                    || *decoded > MAX_TOTAL_BYTES
                {
                    return Err("Public source exceeds 2 MiB per document or 8 MiB combined decoded bytes; coverage is incomplete".into());
                }
                body.extend_from_slice(&chunk);
                if cancelled.load(Ordering::Acquire) {
                    return Err("Public source collection cancelled; coverage is incomplete".into());
                }
            }
            let hash = format!("{:x}", Sha256::digest(&body));
            let text = String::from_utf8(body)
                .map_err(|_| "Public structured sources must use UTF-8 JSON/YAML")?;
            provenance[event]["status"] = json!("loaded");
            provenance[event]["hash"] = json!(hash);
            provenance[event]["bytes"] = json!(text.len());
            return Ok(Loaded {
                uri: url.to_string(),
                text,
                hash,
            });
        }
        Err("Public source redirect limit reached; coverage is incomplete".into())
    }
}
#[derive(Clone, Copy)]
enum SourceKind {
    Primary(bool),
    Reference,
}
struct Loaded {
    uri: String,
    text: String,
    hash: String,
}
struct ParsedSource {
    document: Value,
    uri: Option<String>,
}
struct ScanSource {
    parsed: Arc<ParsedSource>,
    pointer: Option<(String, super::super::importer::Position)>,
    depth: usize,
    ancestors: Vec<String>,
    owner: usize,
}
fn source_aliases(doc: &Value) -> Vec<String> {
    std::iter::once(doc["source_uri"].as_str())
        .chain(std::iter::once(doc["original_url"].as_str()))
        .flatten()
        .map(str::to_owned)
        .chain(
            doc["source_provenance"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|event| {
                    event["original_url"] == doc["original_url"]
                        && event["kind"]
                            == if doc["reference_only"] == true {
                                "reference"
                            } else {
                                "primary"
                            }
                })
                .filter_map(|event| event["source_uri"].as_str().map(str::to_owned)),
        )
        .collect()
}
fn source_error(doc: &mut Value, error: &str) {
    if let Some(old) = doc["source_collection_error"].as_str() {
        if !old.contains(error) {
            doc["source_collection_error"] = json!(format!("{old}; {error}"));
        }
    } else {
        doc["source_collection_error"] = json!(error);
    }
}

pub fn import_cached(documents: &[Value]) -> Result<Value, String> {
    let mut definition=import_openapi_documents(documents).unwrap_or_else(|error|json!({"name":"Public documentation import","description":"","instructions":"Review the complete native catalog. No execution is authorized by documentation.","servers":[],"auth":{"type":"unsupported"},"fields":[],"operations":[],"test_operation":null,"sources":[],"warnings":[error],"coverage":{"complete":false,"source_count":documents.len(),"known_operations":0,"unsupported_operations":0}}));
    let errors = documents
        .iter()
        .filter_map(|doc| doc["source_collection_error"].as_str())
        .collect::<Vec<_>>();
    if !errors.is_empty() {
        definition["coverage"]["complete"] = json!(false);
        definition["warnings"]
            .as_array_mut()
            .unwrap()
            .extend(errors.iter().map(|s| json!(s)));
    }
    definition["source_provenance"] = json!(documents
        .iter()
        .flat_map(|doc| doc["source_provenance"]
            .as_array()
            .into_iter()
            .flatten()
            .cloned())
        .collect::<Vec<_>>());
    definition["coverage"]["reference_documents"] = json!(documents
        .iter()
        .flat_map(|d| d["reference_documents"].as_array().into_iter().flatten())
        .count());
    Ok(definition)
}

pub fn safe_url_label(raw: &str) -> String {
    match url::Url::parse(raw) {
        Ok(mut u) if u.scheme() == "https" && u.host_str().is_some() => {
            let _ = u.set_username("");
            let _ = u.set_password(None);
            u.set_query(None);
            u.set_fragment(None);
            u.to_string()
        }
        _ => "Unsupported public source URL".into(),
    }
}
pub(super) fn checked_url(raw: &str) -> Result<url::Url, String> {
    let error="Use a credential-free, query-free, fragment-free public HTTPS specification URL; export/upload authenticated or signed/parameterized documents instead";
    if raw.len() > 2048
        || raw
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
    {
        return Err(error.into());
    }
    let url = url::Url::parse(raw).map_err(|_| error)?;
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(error.into());
    }
    match url.host().ok_or(error)? {
        url::Host::Ipv4(ip) if !public_address(IpAddr::V4(ip))=>return Err("Public documentation cannot access private, local or special-purpose addresses; export/upload the specification".into()),
        url::Host::Ipv6(ip) if !public_address(IpAddr::V6(ip))=>return Err("Public documentation cannot access private, mapped, local or special-purpose addresses; export/upload the specification".into()),
        url::Host::Domain(host)=>{let host=host.trim_end_matches('.').to_ascii_lowercase();if !host.contains('.') || [".localhost",".local",".internal",".lan",".home",".home.arpa",".test",".invalid"].iter().any(|suffix|host.ends_with(suffix)) {return Err("Public documentation cannot access local/private hostnames; export/upload the specification".into())}},_=>{}
    }
    Ok(url)
}
fn checked_addresses(ips: Vec<IpAddr>, port: u16) -> Result<Vec<SocketAddr>, String> {
    if ips.is_empty() || ips.len() > 16 {
        return Err(
            "Public documentation DNS must return 1–16 addresses; coverage is incomplete".into(),
        );
    }
    if ips.iter().any(|ip| !public_address(*ip)) {
        return Err("Public documentation DNS resolved to a private, mapped or special-purpose address; no request was sent".into());
    }
    Ok(ips
        .into_iter()
        .map(|ip| SocketAddr::new(ip, port))
        .collect())
}
fn public_address(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            !(a == 0
                || a == 10
                || a == 127
                || (a == 100 && (64..=127).contains(&b))
                || (a == 169 && b == 254)
                || (a == 172 && (16..=31).contains(&b))
                || (a == 192
                    && (b == 168 || (b == 0 && [0, 2].contains(&c)) || (b == 88 && c == 99)))
                || (a == 198 && ([18, 19].contains(&b) || (b == 51 && c == 100)))
                || (a == 203 && b == 0 && c == 113)
                || a >= 224)
        }
        IpAddr::V6(ip) => {
            let s = ip.segments();
            (s[0] & 0xe000) == 0x2000
                && !(s[0] == 0x2001 && (s[1] < 0x0200 || s[1] == 0x0db8))
                && s[0] != 0x2002
                && !(s[0] == 0x3fff && s[1] < 0x1000)
        }
    }
}
async fn cancelled_signal(cancelled: &AtomicBool) {
    while !cancelled.load(Ordering::Acquire) {
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

#[cfg(test)]
#[derive(Clone, Default)]
pub(crate) struct FixtureNetwork {
    pub answers: Arc<parking_lot::Mutex<std::collections::HashMap<String, Vec<Vec<IpAddr>>>>>,
    pub dial: std::collections::HashMap<IpAddr, IpAddr>,
    pub root: Option<Vec<u8>>,
}
#[cfg(test)]
#[path = "custom_integrations_issue_29_tests.rs"]
mod tests;
