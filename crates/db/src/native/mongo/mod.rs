mod json;
mod shell;
mod table;

pub(crate) use shell::split as split_script;

use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use domain::{
    ColumnDefinition, ConnectionId, ConstraintDefinition, ConstraintKind, DriverKind,
    IndexDefinition, ObjectKind, TableKind, TableStructure,
};
use futures::{StreamExt, TryStreamExt, stream};
use mongodb::{
    Client, Collection, Database, IndexModel,
    bson::{Bson, Document, doc},
    error::{Error as MongoError, ErrorKind, WriteFailure},
    options::{ClientOptions, IndexOptions},
    results::CollectionType,
};

use self::{
    json::{render, render_document},
    shell::{FindSpec, Op, parse, split},
    table::{field_types, scalar_table, tabulate},
};
use crate::{
    cancel::CancelToken,
    catalog::model::{DatabaseContent, RawDatabase, RawNode},
    error::{DbError, classify_connect_message},
    execute::ScriptRun,
    explain::Plan,
    format::{compact_count, pretty_size},
    native::common::{
        Runner, Step, Table, cancellable, flag, not_applicable, opt, plan_from_text, server,
        text_table,
    },
    outcome::{ExecuteOptions, Notice, NoticeLevel, Output},
    params::{ConnectParams, SslMode},
    sql::Statement,
    structure::common::{NOT_APPLICABLE, empty_stats},
    version::ServerVersion,
};

const KIND: DriverKind = DriverKind::MongoDb;
const SAMPLE_DOCUMENTS: i64 = 50;
const CATALOG_SAMPLED_COLLECTIONS: usize = 100;
const SYSTEM_DATABASES: &[&str] = &["admin", "config", "local"];

pub(crate) struct Driver {
    client: Client,
    database: String,
    closed: AtomicBool,
}

pub(crate) struct Conn {
    database: Option<String>,
}

fn encode(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for byte in raw.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

pub(crate) fn connection_uri(params: &ConnectParams) -> Result<String, DbError> {
    if let Some(uri) = opt(params, &["uri", "url", "connection_string"]) {
        return Ok(uri.to_owned());
    }
    let srv = flag(params, &["srv"]).unwrap_or(false);
    let mut uri = String::from(if srv { "mongodb+srv://" } else { "mongodb://" });
    let x509 = params.auth == crate::auth::AuthMode::Certificate;
    if let Some(user) = params.user_name() {
        uri.push_str(&encode(user));
        if let Some(password) = params.secret().filter(|_| !x509) {
            uri.push(':');
            uri.push_str(&encode(password));
        }
        uri.push('@');
    }
    let host = params.host_name();
    uri.push_str(host);
    if !srv
        && !host.contains(',')
        && !host.ends_with(']')
        && host
            .rsplit_once(':')
            .is_none_or(|(_, port)| port.parse::<u16>().is_err())
    {
        uri.push_str(&format!(":{}", params.effective_port().unwrap_or(27017)));
    }
    uri.push('/');
    if let Some(database) = params.database_name() {
        uri.push_str(&encode(database));
    }
    let mut query: Vec<String> = Vec::new();
    match params.ssl_mode {
        SslMode::Disable => query.push(String::from("tls=false")),
        SslMode::Prefer => {}
        SslMode::Require => {
            query.push(String::from("tls=true"));
            query.push(String::from("tlsAllowInvalidCertificates=true"));
        }
        SslMode::VerifyCa => {
            if params.ssl_ca.is_none() {
                return Err(DbError::InvalidConfig(String::from(
                    "verify-ca needs a CA certificate file. Use verify-full to trust the public certificate authorities instead.",
                )));
            }
            query.push(String::from("tls=true"));
            query.push(String::from("tlsAllowInvalidHostnames=true"));
        }
        SslMode::VerifyFull => query.push(String::from("tls=true")),
    }
    if params.ssl_mode.verifies_certificate()
        && let Some(ca) = &params.ssl_ca
    {
        query.push(format!("tlsCAFile={}", encode(&ca.display().to_string())));
    }
    if params.ssl_mode != SslMode::Disable {
        match (&params.ssl_cert, &params.ssl_key) {
            (Some(cert), key) if key.as_ref().is_none_or(|key| key == cert) => {
                query.push(format!(
                    "tlsCertificateKeyFile={}",
                    encode(&cert.display().to_string())
                ));
            }
            (Some(_), Some(_)) => {
                return Err(DbError::InvalidConfig(String::from(
                    "MongoDB needs the client certificate and key in a single PEM file; set the certificate path to that file and leave the key empty.",
                )));
            }
            _ => {}
        }
    }
    if x509 {
        query.push(String::from("authMechanism=MONGODB-X509"));
        if !params
            .options
            .iter()
            .any(|(key, _)| key.eq_ignore_ascii_case("authSource"))
        {
            query.push(String::from("authSource=%24external"));
        }
    }
    if let Some(name) = params
        .application_name
        .as_deref()
        .filter(|name| !name.is_empty())
    {
        query.push(format!("appName={}", encode(name)));
    }
    for (key, value) in &params.options {
        if ["srv", "uri", "url", "connection_string"]
            .iter()
            .any(|skip| key.eq_ignore_ascii_case(skip))
        {
            continue;
        }
        query.push(format!("{}={}", encode(key), encode(value)));
    }
    if !query.is_empty() {
        uri.push('?');
        uri.push_str(&query.join("&"));
    }
    Ok(uri)
}

fn map_error(error: MongoError) -> DbError {
    match *error.kind {
        ErrorKind::Authentication { .. } => DbError::AuthFailed {
            driver: KIND.name(),
        },
        ErrorKind::Command(ref command) => match command.code {
            13 => DbError::PermissionDenied {
                driver: KIND.name(),
            },
            18 => DbError::AuthFailed {
                driver: KIND.name(),
            },
            50 => DbError::Timeout {
                operation: "MongoDB operation",
                seconds: 0,
            },
            9 => DbError::Syntax {
                message: command.message.clone(),
                position: None,
            },
            _ => server(command.message.clone(), Some(command.code_name.clone())),
        },
        ErrorKind::Write(WriteFailure::WriteError(ref write)) => server(
            write.message.clone(),
            Some(
                write
                    .code_name
                    .clone()
                    .unwrap_or_else(|| write.code.to_string()),
            ),
        ),
        ErrorKind::Write(WriteFailure::WriteConcernError(ref concern)) => {
            server(concern.message.clone(), Some(concern.code_name.clone()))
        }
        ErrorKind::Io(_) | ErrorKind::ConnectionPoolCleared { .. } | ErrorKind::Shutdown => {
            DbError::Closed
        }
        ErrorKind::ServerSelection { ref message, .. } => classify_connect_message(KIND, message),
        ErrorKind::InvalidArgument { ref message, .. } => DbError::InvalidConfig(message.clone()),
        _ => DbError::Other(error.to_string()),
    }
}

fn connect_error(error: MongoError) -> DbError {
    match *error.kind {
        ErrorKind::Authentication { .. } => DbError::AuthFailed {
            driver: KIND.name(),
        },
        ErrorKind::Command(ref command) if command.code == 18 => DbError::AuthFailed {
            driver: KIND.name(),
        },
        ErrorKind::InvalidTlsConfig { ref message, .. } => DbError::Tls {
            driver: KIND.name(),
            detail: message.clone(),
        },
        ErrorKind::InvalidArgument { ref message, .. } => DbError::InvalidConfig(message.clone()),
        ErrorKind::DnsResolve { .. } => DbError::HostNotFound {
            driver: KIND.name(),
        },
        _ => classify_connect_message(KIND, &error.to_string()),
    }
}

fn syntax(message: String) -> DbError {
    DbError::Syntax {
        message,
        position: None,
    }
}

fn number(document: &Document, key: &str) -> Option<u64> {
    match document.get(key)? {
        Bson::Int32(value) => u64::try_from(*value).ok(),
        Bson::Int64(value) => u64::try_from(*value).ok(),
        Bson::Double(value) if *value >= 0.0 => Some(*value as u64),
        _ => None,
    }
}

fn note(message: String) -> Notice {
    Notice {
        level: NoticeLevel::Note,
        code: None,
        message: message.into(),
    }
}

fn index_method(keys: &Document) -> String {
    let kinds: Vec<String> = keys
        .values()
        .filter_map(|value| match value {
            Bson::String(kind) => Some(kind.clone()),
            _ => None,
        })
        .collect();
    if kinds.is_empty() {
        String::from("btree")
    } else {
        kinds.join(", ")
    }
}

fn index_spec(keys: &Document, options: Option<&IndexOptions>) -> String {
    let mut extra = Document::new();
    if let Some(options) = options {
        if let Some(name) = &options.name {
            extra.insert("name", name.clone());
        }
        if options.unique == Some(true) {
            extra.insert("unique", true);
        }
        if options.sparse == Some(true) {
            extra.insert("sparse", true);
        }
        if let Some(expire) = options.expire_after {
            extra.insert("expireAfterSeconds", expire.as_secs() as i64);
        }
        if let Some(filter) = &options.partial_filter_expression {
            extra.insert("partialFilterExpression", filter.clone());
        }
    }
    if extra.is_empty() {
        render_document(keys)
    } else {
        format!("{}, {}", render_document(keys), render_document(&extra))
    }
}

fn find_command(collection: &str, spec: &FindSpec) -> Document {
    let mut command = doc! { "find": collection, "filter": spec.filter.clone() };
    if let Some(projection) = &spec.projection {
        command.insert("projection", projection.clone());
    }
    if let Some(sort) = &spec.sort {
        command.insert("sort", sort.clone());
    }
    if let Some(skip) = spec.skip {
        command.insert("skip", skip as i64);
    }
    if let Some(limit) = spec.limit {
        command.insert("limit", limit);
    }
    command
}

impl Driver {
    pub(crate) async fn connect(params: &ConnectParams) -> Result<Self, DbError> {
        let uri = connection_uri(params)?;
        let mut options = ClientOptions::parse(&uri).await.map_err(connect_error)?;
        let limit = params.connect_timeout.max(Duration::from_secs(1));
        options.connect_timeout = Some(limit);
        options.server_selection_timeout = Some(limit);
        options.max_pool_size = Some(4);
        options.min_pool_size = Some(0);
        let database = params
            .database_name()
            .map(str::to_owned)
            .or_else(|| options.default_database.clone())
            .unwrap_or_else(|| String::from("test"));
        let client = Client::with_options(options).map_err(connect_error)?;
        client
            .database(&database)
            .run_command(doc! { "ping": 1 })
            .await
            .map_err(connect_error)?;
        Ok(Self {
            client,
            database,
            closed: AtomicBool::new(false),
        })
    }

    fn check(&self) -> Result<(), DbError> {
        if self.closed.load(Ordering::SeqCst) {
            Err(DbError::Closed)
        } else {
            Ok(())
        }
    }

    fn db(&self, name: Option<&str>) -> Database {
        self.client.database(
            name.map(str::trim)
                .filter(|name| !name.is_empty())
                .unwrap_or(&self.database),
        )
    }

    pub(crate) fn default_schema(&self) -> &str {
        &self.database
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    pub(crate) async fn close(&self) {
        if !self.closed.swap(true, Ordering::SeqCst) {
            let _ =
                tokio::time::timeout(Duration::from_secs(2), self.client.clone().shutdown()).await;
        }
    }

    pub(crate) async fn ping(&self) -> Result<(), DbError> {
        self.check()?;
        self.db(None)
            .run_command(doc! { "ping": 1 })
            .await
            .map(drop)
            .map_err(map_error)
    }

    pub(crate) async fn server_version(&self) -> Result<ServerVersion, DbError> {
        self.check()?;
        let info = self
            .client
            .database("admin")
            .run_command(doc! { "buildInfo": 1 })
            .await
            .map_err(map_error)?;
        let version = info.get_str("version").unwrap_or("unknown").to_owned();
        let hello = self
            .client
            .database("admin")
            .run_command(doc! { "hello": 1 })
            .await
            .ok();
        let topology = match hello {
            Some(hello) if hello.contains_key("setName") => format!(
                "replica set {}",
                hello.get_str("setName").unwrap_or_default()
            ),
            Some(hello) if hello.get_str("msg").is_ok_and(|msg| msg == "isdbgrid") => {
                String::from("sharded")
            }
            _ => String::from("standalone"),
        };
        Ok(ServerVersion {
            product: KIND,
            version: version.clone().into(),
            raw: format!("MongoDB {version} ({topology})").into(),
        })
    }

    pub(crate) async fn databases(&self) -> Result<Vec<String>, DbError> {
        self.check()?;
        match self.client.list_database_names().await {
            Ok(mut names) => {
                if !names.contains(&self.database) {
                    names.insert(0, self.database.clone());
                }
                Ok(names)
            }
            Err(error) if matches!(map_error(error.clone()), DbError::PermissionDenied { .. }) => {
                Ok(vec![self.database.clone()])
            }
            Err(error) => Err(map_error(error)),
        }
    }

    async fn sample(&self, collection: &Collection<Document>, size: i64) -> Vec<Document> {
        let Ok(cursor) = collection
            .aggregate([doc! { "$sample": { "size": size } }])
            .await
        else {
            return Vec::new();
        };
        cursor
            .take(size as usize)
            .filter_map(|item| async { item.ok() })
            .collect()
            .await
    }

    pub(crate) async fn catalog(
        &self,
        requested: Option<&str>,
    ) -> Result<Vec<RawDatabase>, DbError> {
        let target = requested
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or(&self.database)
            .to_owned();
        let mut names = self.databases().await?;
        if !names.contains(&target) {
            names.push(target.clone());
        }
        names.sort_by_key(|name| (SYSTEM_DATABASES.contains(&name.as_str()), name.clone()));
        let database = self.db(Some(&target));
        let specs: Vec<mongodb::results::CollectionSpecification> = database
            .list_collections()
            .await
            .map_err(map_error)?
            .try_collect()
            .await
            .map_err(map_error)?;
        let mut specs: Vec<_> = specs
            .into_iter()
            .filter(|spec| !spec.name.starts_with("system."))
            .collect();
        specs.sort_by(|a, b| a.name.cmp(&b.name));
        let nodes: Vec<RawNode> = stream::iter(specs.into_iter().enumerate())
            .map(|(index, spec)| {
                let database = database.clone();
                async move {
                    let collection = database.collection::<Document>(&spec.name);
                    let view = spec.collection_type == CollectionType::View;
                    let count = if view {
                        None
                    } else {
                        collection.estimated_document_count().await.ok()
                    };
                    let documents = if index < CATALOG_SAMPLED_COLLECTIONS {
                        self.sample(&collection, SAMPLE_DOCUMENTS).await
                    } else {
                        Vec::new()
                    };
                    let children = field_types(&documents)
                        .into_iter()
                        .map(|(name, types, _)| {
                            let kind = if name == "_id" {
                                ObjectKind::PrimaryKey
                            } else {
                                ObjectKind::Column
                            };
                            RawNode::leaf(kind, name, Some(types.join(" | ")))
                        })
                        .collect();
                    RawNode {
                        kind: if view {
                            ObjectKind::View
                        } else {
                            ObjectKind::Collection
                        },
                        name: spec.name,
                        detail: count.map(|count| format!("{} docs", compact_count(count))),
                        children,
                    }
                }
            })
            .buffered(8)
            .collect()
            .await;
        let mut nodes = Some(nodes);
        Ok(names
            .into_iter()
            .map(|name| {
                let content = (name == target)
                    .then(|| nodes.take().map(DatabaseContent::Nodes))
                    .flatten();
                RawDatabase { name, content }
            })
            .collect())
    }

    pub(crate) async fn structure(
        &self,
        schema: &str,
        name: &str,
    ) -> Result<TableStructure, DbError> {
        self.check()?;
        let database = self.db(Some(schema));
        let spec = database
            .list_collections()
            .filter(doc! { "name": name })
            .await
            .map_err(map_error)?
            .try_next()
            .await
            .map_err(map_error)?
            .ok_or_else(|| {
                DbError::NotFound(format!("Collection `{name}` in `{}`", database.name()))
            })?;
        let collection = database.collection::<Document>(name);
        let view = spec.collection_type == CollectionType::View;
        let documents = self.sample(&collection, SAMPLE_DOCUMENTS).await;
        let sampled = documents.len();
        let indexes: Vec<IndexModel> = if view {
            Vec::new()
        } else {
            match collection.list_indexes().await {
                Ok(cursor) => cursor.try_collect().await.unwrap_or_default(),
                Err(_) => Vec::new(),
            }
        };
        let stats = if view {
            None
        } else {
            database.run_command(doc! { "collStats": name }).await.ok()
        };
        let index_sizes = stats
            .as_ref()
            .and_then(|stats| stats.get_document("indexSizes").ok().cloned())
            .unwrap_or_default();
        let index_scans: Vec<(String, u64)> = if view {
            Vec::new()
        } else {
            match collection.aggregate([doc! { "$indexStats": {} }]).await {
                Ok(cursor) => {
                    cursor
                        .filter_map(|item| async { item.ok() })
                        .filter_map(|stat| async move {
                            let name = stat.get_str("name").ok()?.to_owned();
                            let ops = stat
                                .get_document("accesses")
                                .ok()
                                .and_then(|accesses| number(accesses, "ops"))
                                .unwrap_or(0);
                            Some((name, ops))
                        })
                        .collect()
                        .await
                }
                Err(_) => Vec::new(),
            }
        };
        let unique_fields: Vec<String> = indexes
            .iter()
            .filter(|index| {
                index.options.as_ref().and_then(|options| options.unique) == Some(true)
                    && index.keys.len() == 1
            })
            .filter_map(|index| index.keys.keys().next().cloned())
            .collect();
        let columns = field_types(&documents)
            .into_iter()
            .enumerate()
            .map(|(position, (field, types, seen))| {
                let primary = field == "_id";
                ColumnDefinition {
                    position: u16::try_from(position + 1).unwrap_or(u16::MAX),
                    nullable: !primary && (seen < sampled || types.contains(&"null")),
                    data_type: types.join(" | ").into(),
                    default: None,
                    primary_key: primary,
                    unique: primary || unique_fields.contains(&field),
                    foreign_key: None,
                    comment: None,
                    name: field.into(),
                }
            })
            .collect();
        let index_definitions = indexes
            .iter()
            .map(|index| {
                let options = index.options.as_ref();
                let name = options
                    .and_then(|options| options.name.clone())
                    .unwrap_or_else(|| index.keys.keys().cloned().collect::<Vec<_>>().join("_"));
                let size = number(&index_sizes, &name)
                    .map_or_else(not_applicable, |bytes| pretty_size(bytes).into());
                IndexDefinition {
                    columns: index.keys.keys().map(|key| key.as_str().into()).collect(),
                    unique: name == "_id_"
                        || options.and_then(|options| options.unique) == Some(true),
                    primary: name == "_id_",
                    method: index_method(&index.keys).into(),
                    size,
                    scans: index_scans
                        .iter()
                        .find(|(stat, _)| *stat == name)
                        .map_or(0, |(_, ops)| *ops),
                    name: name.into(),
                }
            })
            .collect();
        let mut constraints = Vec::new();
        if let Some(validator) = &spec.options.validator {
            constraints.push(ConstraintDefinition {
                name: "validator".into(),
                kind: ConstraintKind::Check,
                definition: render_document(validator).into(),
            });
        }
        let count = stats
            .as_ref()
            .and_then(|stats| number(stats, "count"))
            .unwrap_or(0);
        let mut table_stats = empty_stats(count, NOT_APPLICABLE);
        if let Some(stats) = &stats {
            let storage = number(stats, "storageSize");
            let indexes = number(stats, "totalIndexSize");
            let total = number(stats, "totalSize").or_else(|| Some(storage? + indexes?));
            table_stats.total_size =
                total.map_or_else(not_applicable, |bytes| pretty_size(bytes).into());
            table_stats.table_size =
                storage.map_or_else(not_applicable, |bytes| pretty_size(bytes).into());
            table_stats.index_size =
                indexes.map_or_else(not_applicable, |bytes| pretty_size(bytes).into());
        }
        let mut ddl = Vec::new();
        if view {
            let source = spec.options.view_on.clone().unwrap_or_default();
            let pipeline: Vec<Bson> = spec
                .options
                .pipeline
                .clone()
                .unwrap_or_default()
                .into_iter()
                .map(Bson::Document)
                .collect();
            ddl.push(format!(
                "db.createView({}, {}, {})",
                render(&Bson::String(name.to_owned())),
                render(&Bson::String(source)),
                render(&Bson::Array(pipeline))
            ));
        } else {
            let mut options = Document::new();
            if let Some(validator) = &spec.options.validator {
                options.insert("validator", validator.clone());
            }
            if let Some(capped) = spec.options.capped.filter(|capped| *capped) {
                options.insert("capped", capped);
                if let Some(size) = spec.options.size {
                    options.insert("size", size as i64);
                }
            }
            ddl.push(if options.is_empty() {
                format!(
                    "db.createCollection({})",
                    render(&Bson::String(name.to_owned()))
                )
            } else {
                format!(
                    "db.createCollection({}, {})",
                    render(&Bson::String(name.to_owned())),
                    render_document(&options)
                )
            });
            for index in indexes.iter().filter(|index| {
                index
                    .options
                    .as_ref()
                    .and_then(|options| options.name.as_deref())
                    != Some("_id_")
            }) {
                ddl.push(format!(
                    "db.getCollection({}).createIndex({})",
                    render(&Bson::String(name.to_owned())),
                    index_spec(&index.keys, index.options.as_ref())
                ));
            }
        }
        Ok(TableStructure {
            connection: ConnectionId(0),
            schema: database.name().into(),
            name: name.into(),
            kind: if view {
                TableKind::View
            } else {
                TableKind::Table
            },
            owner: not_applicable(),
            comment: Some(
                format!("Fields inferred from a sample of {sampled} document(s).").into(),
            ),
            columns,
            indexes: index_definitions,
            foreign_keys: Vec::new(),
            constraints,
            triggers: Vec::new(),
            stats: table_stats,
            ddl: ddl.join("\n").into(),
        })
    }

    pub(crate) async fn completion_columns(
        &self,
        schema: Option<&str>,
        name: &str,
    ) -> Result<Vec<String>, DbError> {
        self.check()?;
        let collection = self.db(schema).collection::<Document>(name);
        let documents = self.sample(&collection, 20).await;
        Ok(field_types(&documents)
            .into_iter()
            .map(|(name, _, _)| name)
            .collect())
    }

    pub(crate) async fn explain(&self, script: &str) -> Result<Plan, DbError> {
        self.check()?;
        let first = split(script)
            .into_iter()
            .next()
            .ok_or(DbError::EmptyQuery)?;
        let statement = &script[first];
        let op = match parse(statement).map_err(syntax)? {
            Op::Explain(inner) => *inner,
            other => other,
        };
        let command = match &op {
            Op::Find { collection, spec } => find_command(collection, spec),
            Op::Aggregate {
                collection,
                pipeline,
            } => {
                if shell::pipeline_writes(pipeline) {
                    return Err(DbError::ReadOnlyStatement);
                }
                doc! { "aggregate": collection, "pipeline": pipeline.iter().cloned().map(Bson::Document).collect::<Vec<_>>(), "cursor": {} }
            }
            Op::Count {
                collection, filter, ..
            } => doc! { "count": collection, "query": filter.clone() },
            Op::Distinct {
                collection,
                field,
                filter,
            } => doc! { "distinct": collection, "key": field, "query": filter.clone() },
            _ => {
                return Err(DbError::Other(String::from(
                    "Only find, aggregate, count and distinct can be explained.",
                )));
            }
        };
        let plan = self
            .db(None)
            .run_command(doc! { "explain": command, "verbosity": "queryPlanner" })
            .await
            .map_err(map_error)?;
        let planner = plan.get_document("queryPlanner").ok();
        let mut text = Vec::new();
        if let Some(winning) = planner.and_then(|planner| planner.get_document("winningPlan").ok())
        {
            text.push(String::from("Winning plan:"));
            describe_plan(winning, 1, &mut text);
        }
        text.push(String::new());
        text.push(render_document(&plan));
        Ok(plan_from_text(statement, text.join("\n")))
    }

    pub(crate) async fn session(&self) -> Result<Conn, DbError> {
        self.check()?;
        Ok(Conn { database: None })
    }

    pub(crate) async fn execute(
        &self,
        mut session: Option<&mut Conn>,
        script: &str,
        options: &ExecuteOptions,
        cancel: &CancelToken,
    ) -> Result<ScriptRun, DbError> {
        self.check()?;
        let statements: Vec<Statement<'_>> = split(script)
            .into_iter()
            .map(|span| Statement {
                text: &script[span.clone()],
                span,
            })
            .collect();
        let mut current = options
            .database
            .clone()
            .filter(|name| !name.trim().is_empty())
            .or_else(|| session.as_ref().and_then(|conn| conn.database.clone()))
            .unwrap_or_else(|| self.database.clone());
        let read_only = |text: &str| match parse(text) {
            Ok(op) if op.is_write() => Some(DbError::ReadOnlyStatement),
            _ => None,
        };
        let limit = options.row_limit;
        let mut runner = Runner::new(
            &statements,
            options,
            cancel,
            Some(&read_only as &crate::native::common::ReadOnlyCheck),
        )?;
        while let Some(statement) = runner.next() {
            let started = std::time::Instant::now();
            let finished: Option<Result<Step, DbError>> = cancellable(cancel, async {
                let op = parse(statement.executable()).map_err(syntax)?;
                if let Op::Use(name) = &op {
                    current = name.clone();
                    if let Some(conn) = session.as_deref_mut() {
                        conn.database = Some(name.clone());
                    }
                    return Ok(Step::one(Output::Affected(0))
                        .with_notices(vec![note(format!("Switched to database {name}."))]));
                }
                self.run(op, &current, limit, statement.text).await
            })
            .await;
            runner.record(&statement, started.elapsed(), finished);
        }
        Ok(runner.finish())
    }

    async fn documents(
        cursor: mongodb::Cursor<Document>,
        limit: Option<usize>,
    ) -> Result<(Vec<Document>, bool), DbError> {
        let mut cursor = cursor;
        let mut documents = Vec::new();
        while let Some(document) = cursor.try_next().await.map_err(map_error)? {
            if limit.is_some_and(|limit| documents.len() >= limit) {
                return Ok((documents, true));
            }
            documents.push(document);
        }
        Ok((documents, false))
    }

    async fn run(
        &self,
        op: Op,
        database: &str,
        limit: Option<usize>,
        statement: &str,
    ) -> Result<Step, DbError> {
        let db = self.db(Some(database));
        let rows = |table: Table| Ok(Step::one(table.into_output(statement, Duration::ZERO)));
        match op {
            Op::Use(_) => Ok(Step::default()),
            Op::ShowDatabases => {
                let names = self.client.list_database_names().await.map_err(map_error)?;
                rows(text_table("name", names))
            }
            Op::ShowCollections | Op::CollectionNames => {
                let mut names = db.list_collection_names().await.map_err(map_error)?;
                names.sort();
                rows(text_table("name", names))
            }
            Op::DatabaseStats => {
                let stats = db
                    .run_command(doc! { "dbStats": 1 })
                    .await
                    .map_err(map_error)?;
                rows(tabulate(&[stats], limit, false))
            }
            Op::Command { admin, command } => {
                let target = if admin {
                    self.client.database("admin")
                } else {
                    db
                };
                let reply = target.run_command(command).await.map_err(map_error)?;
                let batch = reply
                    .get_document("cursor")
                    .ok()
                    .and_then(|cursor| cursor.get_array("firstBatch").ok())
                    .map(|batch| {
                        batch
                            .iter()
                            .filter_map(|item| item.as_document().cloned())
                            .collect::<Vec<_>>()
                    });
                match batch {
                    Some(documents) => rows(tabulate(&documents, limit, false)),
                    None => rows(tabulate(&[reply], limit, false)),
                }
            }
            Op::CreateCollection(name) => {
                db.create_collection(&name).await.map_err(map_error)?;
                Ok(Step::one(Output::Affected(0))
                    .with_notices(vec![note(format!("Created collection {name}."))]))
            }
            Op::DropDatabase => {
                db.drop().await.map_err(map_error)?;
                Ok(Step::one(Output::Affected(0))
                    .with_notices(vec![note(format!("Dropped database {database}."))]))
            }
            Op::Find { collection, spec } => {
                let collection = db.collection::<Document>(&collection);
                let fetch = limit.map(|limit| limit as i64 + 1);
                let limit_value = match (spec.limit.filter(|limit| *limit != 0), fetch) {
                    (Some(asked), Some(cap)) => Some(asked.abs().min(cap)),
                    (Some(asked), None) => Some(asked.abs()),
                    (None, cap) => cap,
                };
                let mut find = collection.find(spec.filter);
                if let Some(projection) = spec.projection {
                    find = find.projection(projection);
                }
                if let Some(sort) = spec.sort {
                    find = find.sort(sort);
                }
                if let Some(skip) = spec.skip {
                    find = find.skip(skip);
                }
                if let Some(limit) = limit_value {
                    find = find.limit(limit);
                }
                let cursor = find.await.map_err(map_error)?;
                let (documents, more) = Self::documents(cursor, limit).await?;
                rows(tabulate(&documents, limit, more))
            }
            Op::Count {
                collection,
                filter,
                spec,
            } => {
                let collection = db.collection::<Document>(&collection);
                let mut count = collection.count_documents(filter);
                if let Some(spec) = spec {
                    if let Some(skip) = spec.skip {
                        count = count.skip(skip);
                    }
                    if let Some(limit) = spec.limit.filter(|limit| *limit > 0) {
                        count = count.limit(limit as u64);
                    }
                }
                let total = count.await.map_err(map_error)?;
                rows(scalar_table(
                    "count",
                    &[Bson::Int64(i64::try_from(total).unwrap_or(i64::MAX))],
                    limit,
                ))
            }
            Op::EstimatedCount { collection } => {
                let total = db
                    .collection::<Document>(&collection)
                    .estimated_document_count()
                    .await
                    .map_err(map_error)?;
                rows(scalar_table(
                    "count",
                    &[Bson::Int64(i64::try_from(total).unwrap_or(i64::MAX))],
                    limit,
                ))
            }
            Op::Distinct {
                collection,
                field,
                filter,
            } => {
                let values = db
                    .collection::<Document>(&collection)
                    .distinct(&field, filter)
                    .await
                    .map_err(map_error)?;
                rows(scalar_table(&field, &values, limit))
            }
            Op::Aggregate {
                collection,
                mut pipeline,
            } => {
                if let Some(cap) = limit.filter(|_| !shell::pipeline_writes(&pipeline)) {
                    pipeline.push(doc! { "$limit": cap as i64 + 1 });
                }
                let cursor = db
                    .collection::<Document>(&collection)
                    .aggregate(pipeline)
                    .await
                    .map_err(map_error)?;
                let (documents, more) = Self::documents(cursor, limit).await?;
                rows(tabulate(&documents, limit, more))
            }
            Op::InsertOne {
                collection,
                document,
            } => {
                let result = db
                    .collection::<Document>(&collection)
                    .insert_one(document)
                    .await
                    .map_err(map_error)?;
                Ok(
                    Step::one(Output::Affected(1)).with_notices(vec![note(format!(
                        "Inserted {}.",
                        render(&result.inserted_id)
                    ))]),
                )
            }
            Op::InsertMany {
                collection,
                documents,
            } => {
                if documents.is_empty() {
                    return Ok(Step::one(Output::Affected(0)));
                }
                let result = db
                    .collection::<Document>(&collection)
                    .insert_many(documents)
                    .await
                    .map_err(map_error)?;
                Ok(Step::one(
                    Output::Affected(result.inserted_ids.len() as u64),
                ))
            }
            Op::Update {
                collection,
                filter,
                update,
                many,
                upsert,
            } => {
                let collection = db.collection::<Document>(&collection);
                let modifications: mongodb::options::UpdateModifications = match update {
                    Bson::Array(stages) => stages
                        .into_iter()
                        .filter_map(|stage| stage.as_document().cloned())
                        .collect::<Vec<_>>()
                        .into(),
                    Bson::Document(document) => document.into(),
                    _ => {
                        return Err(syntax(String::from(
                            "The update must be an object or a pipeline",
                        )));
                    }
                };
                let result = if many {
                    collection
                        .update_many(filter, modifications)
                        .upsert(upsert)
                        .await
                } else {
                    collection
                        .update_one(filter, modifications)
                        .upsert(upsert)
                        .await
                }
                .map_err(map_error)?;
                let mut notices = vec![note(format!(
                    "Matched {}, modified {}.",
                    result.matched_count, result.modified_count
                ))];
                if let Some(id) = &result.upserted_id {
                    notices.push(note(format!("Upserted {}.", render(id))));
                }
                Ok(Step::one(Output::Affected(
                    result.modified_count + u64::from(result.upserted_id.is_some()),
                ))
                .with_notices(notices))
            }
            Op::Replace {
                collection,
                filter,
                replacement,
                upsert,
            } => {
                let result = db
                    .collection::<Document>(&collection)
                    .replace_one(filter, replacement)
                    .upsert(upsert)
                    .await
                    .map_err(map_error)?;
                Ok(Step::one(Output::Affected(
                    result.modified_count + u64::from(result.upserted_id.is_some()),
                )))
            }
            Op::Delete {
                collection,
                filter,
                many,
            } => {
                let collection = db.collection::<Document>(&collection);
                let result = if many {
                    collection.delete_many(filter).await
                } else {
                    collection.delete_one(filter).await
                }
                .map_err(map_error)?;
                Ok(Step::one(Output::Affected(result.deleted_count)))
            }
            Op::CreateIndex {
                collection,
                keys,
                options,
            } => {
                let options: Option<IndexOptions> = if options.is_empty() {
                    None
                } else {
                    Some(
                        mongodb::bson::from_document(options)
                            .map_err(|error| syntax(format!("Invalid index options: {error}")))?,
                    )
                };
                let model = IndexModel::builder().keys(keys).options(options).build();
                let result = db
                    .collection::<Document>(&collection)
                    .create_index(model)
                    .await
                    .map_err(map_error)?;
                Ok(Step::one(Output::Affected(0))
                    .with_notices(vec![note(format!("Created index {}.", result.index_name))]))
            }
            Op::DropIndex { collection, name } => {
                let index: Bson = name;
                db.run_command(doc! { "dropIndexes": collection, "index": index })
                    .await
                    .map_err(map_error)?;
                Ok(Step::one(Output::Affected(0)))
            }
            Op::Indexes { collection } => {
                let reply = db
                    .run_command(doc! { "listIndexes": collection })
                    .await
                    .map_err(map_error)?;
                let documents: Vec<Document> = reply
                    .get_document("cursor")
                    .ok()
                    .and_then(|cursor| cursor.get_array("firstBatch").ok())
                    .map(|batch| {
                        batch
                            .iter()
                            .filter_map(|item| item.as_document().cloned())
                            .collect()
                    })
                    .unwrap_or_default();
                rows(tabulate(&documents, limit, false))
            }
            Op::CollectionStats { collection } => {
                let stats = db
                    .run_command(doc! { "collStats": collection })
                    .await
                    .map_err(map_error)?;
                rows(tabulate(&[stats], limit, false))
            }
            Op::DropCollection { collection } => {
                db.collection::<Document>(&collection)
                    .drop()
                    .await
                    .map_err(map_error)?;
                Ok(Step::one(Output::Affected(0))
                    .with_notices(vec![note(format!("Dropped collection {collection}."))]))
            }
            Op::Explain(_) => {
                let plan = Box::pin(self.explain(statement)).await?;
                Ok(Step::one(Output::Rows(plan.rows)))
            }
        }
    }
}

fn describe_plan(stage: &Document, depth: usize, out: &mut Vec<String>) {
    let name = stage.get_str("stage").unwrap_or("?");
    let mut line = format!("{}{name}", "  ".repeat(depth));
    if let Ok(index) = stage.get_str("indexName") {
        line.push_str(&format!(" using {index}"));
    }
    if let Ok(filter) = stage.get_document("filter") {
        line.push_str(&format!(" filter {}", render_document(filter)));
    }
    out.push(line);
    if let Ok(input) = stage.get_document("inputStage") {
        describe_plan(input, depth + 1, out);
    }
    if let Ok(inputs) = stage.get_array("inputStages") {
        for input in inputs.iter().filter_map(Bson::as_document) {
            describe_plan(input, depth + 1, out);
        }
    }
    if let Ok(query_plan) = stage.get_document("queryPlan") {
        describe_plan(query_plan, depth + 1, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connection_uris_are_built_from_the_form_fields() {
        let mut params = ConnectParams::new(DriverKind::MongoDb);
        params.host = String::from("mongo.internal");
        params.user = Some(String::from("app@corp"));
        params.password = Some(String::from("p:ss/word"));
        params.database = Some(String::from("shop"));
        params.ssl_mode = SslMode::Require;
        params
            .options
            .push((String::from("authSource"), String::from("admin")));
        let uri = connection_uri(&params).expect("uri");
        assert_eq!(
            uri,
            "mongodb://app%40corp:p%3Ass%2Fword@mongo.internal:27017/shop?tls=true&tlsAllowInvalidCertificates=true&appName=Cryo&authSource=admin"
        );
        params.options = vec![(String::from("srv"), String::from("true"))];
        params.ssl_mode = SslMode::Prefer;
        params.application_name = None;
        assert_eq!(
            connection_uri(&params).expect("uri"),
            "mongodb+srv://app%40corp:p%3Ass%2Fword@mongo.internal/shop"
        );
        params.options = vec![(
            String::from("uri"),
            String::from("mongodb://a,b/?replicaSet=rs"),
        )];
        assert_eq!(
            connection_uri(&params).expect("uri"),
            "mongodb://a,b/?replicaSet=rs"
        );
    }

    #[test]
    fn x509_uris_use_the_external_source_and_no_password() {
        let mut params = ConnectParams::new(DriverKind::MongoDb);
        params.host = String::from("mongo.internal");
        params.password = Some(String::from("ignored"));
        params.auth = crate::auth::AuthMode::Certificate;
        params.ssl_mode = SslMode::VerifyFull;
        params.ssl_cert = Some(std::path::PathBuf::from("/certs/client.pem"));
        params.application_name = None;
        assert_eq!(
            connection_uri(&params).expect("uri"),
            "mongodb://mongo.internal:27017/?tls=true&tlsCertificateKeyFile=%2Fcerts%2Fclient.pem&authMechanism=MONGODB-X509&authSource=%24external"
        );
    }

    #[test]
    fn verify_ca_needs_a_ca_file() {
        let mut params = ConnectParams::new(DriverKind::MongoDb);
        params.host = String::from("mongo.internal");
        params.application_name = None;
        params.ssl_mode = SslMode::VerifyCa;
        assert!(matches!(
            connection_uri(&params),
            Err(DbError::InvalidConfig(_))
        ));
        params.ssl_ca = Some(std::path::PathBuf::from("/certs/ca.pem"));
        assert_eq!(
            connection_uri(&params).expect("uri"),
            "mongodb://mongo.internal:27017/?tls=true&tlsAllowInvalidHostnames=true&tlsCAFile=%2Fcerts%2Fca.pem"
        );
    }

    #[test]
    fn replica_set_host_lists_keep_their_ports() {
        let mut params = ConnectParams::new(DriverKind::MongoDb);
        params.host = String::from("a:27017,b:27018");
        params.application_name = None;
        assert_eq!(
            connection_uri(&params).expect("uri"),
            "mongodb://a:27017,b:27018/"
        );
    }
}
