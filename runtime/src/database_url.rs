//! `DATABASE_URL` (T053): the one-line connection setting of Node (Prisma, Sequelize, Knex),
//! Symfony/Doctrine, Django (dj-database-url), Rails and Go projects, such as
//! `postgresql://app:secret@localhost:5432/shop?schema=public`.
//!
//! Only what the app uses is read: engine, host, port, database, user and password. Options
//! that change how the login works (TLS, sockets, extra settings sent to the server) are not
//! applied by the app's connection test, so a URL with them is reported as not tested instead
//! of giving a result that may not match the project's own connection.

use crate::databases::DatabaseEngine;

/// The parts of a connection URL the app uses. The password never leaves this crate's
/// credential type, which hides it in `Debug`.
#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct DatabaseUrl {
    pub engine: Option<DatabaseEngine>,
    pub host: Option<String>,
    pub port: Option<u16>,
    pub database: Option<String>,
    pub user: Option<String>,
    pub password: Option<String>,
    /// Options of the query string the connection test does not apply, by name.
    pub unsupported: Vec<String>,
    /// SQL Server `encrypt` and `trustServerCertificate`, which the test applies as the
    /// project does (Prisma writes `trustServerCertificate=true` for a local server).
    pub encrypt: Option<bool>,
    pub trust_server_certificate: Option<bool>,
}

/// `true`/`false` as connection strings write them; anything else is not understood.
fn flag(value: &str) -> Option<bool> {
    match value.to_ascii_lowercase().as_str() {
        "true" | "yes" | "1" => Some(true),
        "false" | "no" | "0" => Some(false),
        _ => None,
    }
}

impl std::fmt::Debug for DatabaseUrl {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("DatabaseUrl")
            .field("engine", &self.engine)
            .field("host", &self.host)
            .field("port", &self.port)
            .field("database", &self.database)
            .field("user", &self.user)
            .field("password", &self.password.as_ref().map(|_| "••••"))
            .field("unsupported", &self.unsupported)
            .field("encrypt", &self.encrypt)
            .field("trust_server_certificate", &self.trust_server_certificate)
            .finish()
    }
}

/// The engine a URL scheme names. Driver suffixes such as `postgresql+asyncpg` (SQLAlchemy)
/// or `mysql2` (Rails, Knex) count as their engine.
fn engine_of(scheme: &str) -> Option<DatabaseEngine> {
    let scheme = scheme.to_ascii_lowercase();
    let base = scheme.split('+').next().unwrap_or(&scheme);
    match base {
        "postgres" | "postgresql" | "pgsql" | "pg" => Some(DatabaseEngine::PostgreSql),
        "mysql" | "mysql2" | "mysqli" => Some(DatabaseEngine::MySql),
        "mariadb" => Some(DatabaseEngine::MariaDb),
        "sqlserver" | "mssql" | "sqlsrv" => Some(DatabaseEngine::SqlServer),
        "sqlite" | "sqlite3" | "file" => Some(DatabaseEngine::Sqlite),
        _ => None,
    }
}

/// Options that change how the login is made, which the app's test does not apply. Others
/// (`schema`, `connection_limit`, `charset`, `serverVersion`…) only matter after the login.
fn changes_the_login(option: &str) -> bool {
    let option = option.to_ascii_lowercase();
    option.starts_with("ssl")
        || option.starts_with("tls")
        || matches!(
            option.as_str(),
            "options"
                | "socket"
                | "unix_socket"
                | "host"
                | "hostaddr"
                | "authsource"
                | "authmechanism"
                | "auth_plugin"
                | "encrypt"
                | "trustservercertificate"
                | "integratedsecurity"
                | "authentication"
                | "passfile"
                | "service"
                | "target_session_attrs"
                | "channel_binding"
                | "gssencmode"
                | "krbsrvname"
        )
}

/// `%XX` sequences turned into bytes, as URLs encode `@`, `:` or `/` inside a password.
/// Invalid sequences stay as written.
fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && let Some(hex) = text.get(index + 1..index + 3)
            && let Ok(byte) = u8::from_str_radix(hex, 16)
        {
            decoded.push(byte);
            index += 3;
            continue;
        }
        decoded.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

/// Reads a connection URL. Returns `None` when the text is not a URL of a known engine.
pub(crate) fn parse(text: &str) -> Option<DatabaseUrl> {
    let text = text.trim();
    let (scheme, rest) = text.split_once(':')?;
    let engine = engine_of(scheme)?;
    let mut url = DatabaseUrl {
        engine: Some(engine),
        ..DatabaseUrl::default()
    };
    // SQLite names a file (`file:./dev.db`, `sqlite:///db.sqlite3`): nothing to connect to.
    if engine == DatabaseEngine::Sqlite {
        return Some(url);
    }
    let rest = rest.strip_prefix("//")?;
    // Prisma and JDBC write SQL Server as `sqlserver://host:1433;database=shop;user=sa;…`.
    if engine == DatabaseEngine::SqlServer && rest.contains(';') {
        return Some(sql_server_settings(url, rest));
    }
    let (rest, query) = match rest.split_once('?') {
        Some((before, query)) => (before, Some(query)),
        None => (rest, None),
    };
    let rest = rest.split('#').next().unwrap_or(rest);
    let (authority, path) = match rest.split_once('/') {
        Some((authority, path)) => (authority, path),
        None => (rest, ""),
    };
    // The last `@` ends the access data: an unencoded `@` in a password stays in it.
    let (access, address) = match authority.rsplit_once('@') {
        Some((access, address)) => (Some(access), address),
        None => (None, authority),
    };
    if let Some(access) = access {
        let (user, password) = match access.split_once(':') {
            Some((user, password)) => (user, Some(password)),
            None => (access, None),
        };
        url.user = Some(percent_decode(user)).filter(|user| !user.is_empty());
        url.password = password.map(percent_decode);
    }
    // `[::1]:5432` keeps the brackets of an IPv6 address; a comma lists several hosts,
    // which the app does not choose between.
    if address.contains(',') {
        url.unsupported.push("vários hosts".to_owned());
    }
    let (host, port) = if let Some(inside) = address.strip_prefix('[') {
        let (ip, after) = inside.split_once(']')?;
        (format!("[{ip}]"), after.strip_prefix(':'))
    } else {
        match address.rsplit_once(':') {
            Some((host, port)) => (host.to_owned(), Some(port)),
            None => (address.to_owned(), None),
        }
    };
    url.host = Some(percent_decode(&host)).filter(|host| !host.is_empty());
    url.port = match port {
        Some(port) => port.parse::<u16>().ok().filter(|port| *port > 0),
        None => engine.default_port(),
    };
    let database = percent_decode(path.trim_end_matches('/'));
    url.database = Some(database).filter(|database| !database.is_empty());
    for option in query.unwrap_or_default().split('&') {
        let name = percent_decode(option.split('=').next().unwrap_or_default());
        if !name.is_empty() && changes_the_login(&name) && !url.unsupported.contains(&name) {
            url.unsupported.push(name);
        }
    }
    Some(url)
}

/// `host[:port];key=value;…`, the SQL Server form of Prisma and JDBC. Keys are not case
/// sensitive and have the usual aliases (`initial catalog`, `uid`, `pwd`).
/// The `;`-separated parts of a SQL Server connection string; a value in braces may hold a
/// `;` (`password={Se;nha}`).
fn sql_server_parts(rest: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut in_braces = false;
    for (index, character) in rest.char_indices() {
        match character {
            '{' => in_braces = true,
            '}' => in_braces = false,
            ';' if !in_braces => {
                parts.push(&rest[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    parts.push(&rest[start..]);
    parts
}

fn sql_server_settings(mut url: DatabaseUrl, rest: &str) -> DatabaseUrl {
    let mut parts = sql_server_parts(rest).into_iter();
    let address = parts.next().unwrap_or_default();
    let (host, port) = match address.rsplit_once(':') {
        Some((host, port)) => (host, port.parse::<u16>().ok().filter(|port| *port > 0)),
        None => (address, DatabaseEngine::SqlServer.default_port()),
    };
    url.host = Some(percent_decode(host)).filter(|host| !host.is_empty());
    url.port = port;
    for part in parts {
        let Some((key, value)) = part.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let value = percent_decode(value.trim())
            .trim_matches(['{', '}'])
            .to_owned();
        match key.to_ascii_lowercase().as_str() {
            "database" | "initial catalog" => {
                url.database = Some(value).filter(|database| !database.is_empty());
            }
            "user" | "username" | "uid" | "user id" => {
                url.user = Some(value).filter(|user| !user.is_empty());
            }
            "password" | "pwd" => url.password = Some(value),
            "encrypt" if flag(&value).is_some() => url.encrypt = flag(&value),
            "trustservercertificate" if flag(&value).is_some() => {
                url.trust_server_certificate = flag(&value);
            }
            _ if changes_the_login(key) && !url.unsupported.iter().any(|name| name == key) => {
                url.unsupported.push(key.to_owned());
            }
            _ => {}
        }
    }
    url
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_engine_address_database_and_access_data() {
        let url =
            parse("postgresql://app:MARCA-SENHA-7@localhost:5433/loja?schema=public").unwrap();
        assert_eq!(url.engine, Some(DatabaseEngine::PostgreSql));
        assert_eq!(url.host.as_deref(), Some("localhost"));
        assert_eq!(url.port, Some(5433));
        assert_eq!(url.database.as_deref(), Some("loja"));
        assert_eq!(url.user.as_deref(), Some("app"));
        assert_eq!(url.password.as_deref(), Some("MARCA-SENHA-7"));
        // `schema` only matters after the login.
        assert!(url.unsupported.is_empty());
        assert!(!format!("{url:?}").contains("MARCA-SENHA-7"));
    }

    #[test]
    fn each_scheme_names_its_engine_and_default_port() {
        for (text, engine, port) in [
            (
                "postgres://u@127.0.0.1/db",
                DatabaseEngine::PostgreSql,
                Some(5432),
            ),
            (
                "postgresql+asyncpg://u@localhost/db",
                DatabaseEngine::PostgreSql,
                Some(5432),
            ),
            ("mysql://u@localhost/db", DatabaseEngine::MySql, Some(3306)),
            ("mysql2://u@localhost/db", DatabaseEngine::MySql, Some(3306)),
            (
                "mariadb://u@localhost/db",
                DatabaseEngine::MariaDb,
                Some(3306),
            ),
            (
                "sqlserver://u@localhost/db",
                DatabaseEngine::SqlServer,
                Some(1433),
            ),
        ] {
            let url = parse(text).unwrap();
            assert_eq!(url.engine, Some(engine), "{text}");
            assert_eq!(url.port, port, "{text}");
        }
        assert!(parse("redis://localhost:6379").is_none());

        // Prisma's SQL Server form.
        let url = parse(
            "sqlserver://127.0.0.1:14331;database=vendas;user=sa;password={Se;nha};encrypt=true",
        )
        .unwrap();
        assert_eq!(url.engine, Some(DatabaseEngine::SqlServer));
        assert_eq!(url.host.as_deref(), Some("127.0.0.1"));
        assert_eq!(url.port, Some(14331));
        assert_eq!(url.database.as_deref(), Some("vendas"));
        assert_eq!(url.user.as_deref(), Some("sa"));
        // A value in braces keeps its `;`.
        assert_eq!(url.password.as_deref(), Some("Se;nha"));
        // The test encrypts as the project asks.
        assert_eq!(url.encrypt, Some(true));
        assert!(url.unsupported.is_empty());
        // What Prisma writes for a local server: the test applies both options.
        let url = parse(
            "sqlserver://localhost:1433;database=vendas;user=sa;password=x;encrypt=false;trustServerCertificate=true",
        )
        .unwrap();
        assert_eq!(url.encrypt, Some(false));
        assert_eq!(url.trust_server_certificate, Some(true));
        assert!(url.unsupported.is_empty());
        // A value the test does not know how to apply keeps it from running.
        let url =
            parse("sqlserver://localhost;database=v;user=sa;password=x;encrypt=strict").unwrap();
        assert_eq!(url.unsupported, ["encrypt"]);
        let url = parse("sqlserver://localhost;Initial Catalog=loja;UID=app;PWD=x").unwrap();
        assert_eq!(url.port, Some(1433));
        assert_eq!(url.database.as_deref(), Some("loja"));
        assert_eq!(url.user.as_deref(), Some("app"));
        assert_eq!(url.password.as_deref(), Some("x"));
        assert!(parse("not a url").is_none());
    }

    #[test]
    fn sqlite_urls_name_a_file_and_nothing_to_connect_to() {
        for text in [
            "file:./dev.db",
            "sqlite:///db.sqlite3",
            "sqlite3:storage/app.db",
        ] {
            let url = parse(text).unwrap();
            assert_eq!(url.engine, Some(DatabaseEngine::Sqlite), "{text}");
            assert_eq!((url.host, url.port), (None, None), "{text}");
        }
    }

    #[test]
    fn encoded_characters_and_ipv6_addresses_are_read() {
        let url = parse("mysql://dev%40corp:p%40ss%3Aword@[::1]:3307/my%20db").unwrap();
        assert_eq!(url.user.as_deref(), Some("dev@corp"));
        assert_eq!(url.password.as_deref(), Some("p@ss:word"));
        assert_eq!(url.host.as_deref(), Some("[::1]"));
        assert_eq!(url.port, Some(3307));
        assert_eq!(url.database.as_deref(), Some("my db"));
        // An unencoded `@` in the password: the last one ends the access data.
        let url = parse("postgres://app:a@b@localhost/db").unwrap();
        assert_eq!(url.password.as_deref(), Some("a@b"));
        assert_eq!(url.host.as_deref(), Some("localhost"));
    }

    #[test]
    fn options_that_change_the_login_are_named_and_others_ignored() {
        let url = parse(
            "postgres://u:p@localhost/db?sslmode=require&connection_limit=5&sslrootcert=ca.pem&sslmode=verify-full",
        )
        .unwrap();
        assert_eq!(url.unsupported, ["sslmode", "sslrootcert"]);
        let url = parse("mysql://u@localhost/db?charset=utf8mb4&serverVersion=8.0").unwrap();
        assert!(url.unsupported.is_empty());
        let url = parse("postgres://u@db1:5432,db2:5432/app").unwrap();
        assert_eq!(url.unsupported, ["vários hosts"]);
    }

    #[test]
    fn missing_parts_stay_missing() {
        let url = parse("postgres://localhost").unwrap();
        assert_eq!(url.user, None);
        assert_eq!(url.password, None);
        assert_eq!(url.database, None);
        assert_eq!(url.port, Some(5432));
        let url = parse("mysql://root:@localhost:notaport/app").unwrap();
        assert_eq!(url.password.as_deref(), Some(""));
        assert_eq!(url.port, None);
    }
}
