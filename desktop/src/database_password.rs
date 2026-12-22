//! A PostgreSQL project without a password (T048). PostgreSQL treats an empty password as no
//! password, and its client never sends one, so a project whose `.env` keeps Laravel's default
//! `DB_PASSWORD=` could never log in, and "Corrigir conexão" would set the same empty password
//! again. After a confirmation, the app creates a random password and writes it in the
//! project's own configuration file, then gives it to the project's user on the app's server.
//!
//! The file goes first: if the server step fails afterwards, the file already holds a password
//! and the next start creates or fixes the user with it, so the file and the server never end
//! up with different passwords. A file the app cannot change safely (tracked by Git, a
//! password written with a variable, a format the app does not edit) is never touched, and
//! neither is the server: the card says why. The password is never shown.

use super::*;
use localcodepilot_runtime::connection_edit::{
    ConnectionKey, FieldRefusal, connection_fields, write_connection_fields,
};
use localcodepilot_runtime::database_connection::DatabaseCredentials;
use localcodepilot_runtime::database_servers;
use localcodepilot_runtime::databases::{DatabaseEngine, DatabaseRequirement};

/// The setting the password goes to, in the texts.
pub(super) const PASSWORD_SETTING: &str = "DB_PASSWORD";

/// Whether this project needs a password created before its PostgreSQL can be prepared: the
/// engine refuses an empty one. A password written with a variable is not empty: it is one the
/// app cannot read, and stays as it is.
pub(super) fn needs_generated_password(
    requirement: &DatabaseRequirement,
    credentials: &DatabaseCredentials,
) -> bool {
    requirement.engine == DatabaseEngine::PostgreSql
        && credentials.password_for_setup().is_empty()
        && !credentials.unresolved.contains(&"senha")
}

/// Why the password cannot be written to `source`, in plain words for "Detalhes", or `None`
/// when it can. `tracked` says whether Git tracks the file (asked by the caller, since it runs
/// Git).
pub(super) fn generated_password_refusal(source: &Path, tracked: bool) -> Option<String> {
    let name = file_name(source);
    let Some(fields) = connection_fields(source) else {
        return Some(format!(
            "O LocalCodePilot não altera {name}: o arquivo não pôde ser lido ou não está num formato que o app edita."
        ));
    };
    match fields
        .iter()
        .find(|field| field.key == ConnectionKey::Password)
        .and_then(|field| field.refusal)
    {
        Some(FieldRefusal::Variable) => {
            return Some(format!(
                "{PASSWORD_SETTING} em {name} usa uma variável; o LocalCodePilot não a substitui."
            ));
        }
        Some(FieldRefusal::Unsafe) => {
            return Some(format!(
                "{PASSWORD_SETTING} aparece mais de uma vez ou de um jeito que o LocalCodePilot não altera com segurança em {name}."
            ));
        }
        None => {}
    }
    tracked.then(|| {
        format!(
            "{name} está no Git: uma senha gravada nele iria para o repositório. Defina a senha numa cópia que não esteja no Git, como .env.local, ou em Alterar dados de conexão num arquivo fora do Git."
        )
    })
}

/// Creates a password and writes it in `source`, after a private copy of the file outside the
/// project. Only the password line changes. Returns the password, for the server step.
pub(super) fn write_generated_password(source: &Path) -> Result<String, String> {
    write_generated_password_with(source, |file, contents| {
        database_ui::keep_private_copy(file, contents)
    })
}

fn write_generated_password_with(
    source: &Path,
    keep_copy: impl FnOnce(&Path, &[u8]) -> Result<PathBuf, String>,
) -> Result<String, String> {
    let password = database_servers::new_project_password().map_err(|error| error.to_string())?;
    let original = fs::read(source)
        .map_err(|error| format!("não foi possível ler {}: {error}", display_path(source)))?;
    let text = String::from_utf8(original.clone())
        .map_err(|_| "o arquivo não está em UTF-8".to_owned())?;
    let written = write_connection_fields(
        &text,
        source,
        &[(ConnectionKey::Password, password.clone())],
    )?;
    keep_copy(source, &original)?;
    fs::write(source, written.as_bytes())
        .map_err(|error| format!("não foi possível alterar {}: {error}", display_path(source)))?;
    Ok(password)
}

/// The paragraph of the first-time confirmation.
pub(super) fn prepare_paragraph(source: &Path) -> String {
    format!(
        "A senha do banco neste projeto está vazia. O LocalCodePilot vai criar uma senha e gravá-la em {PASSWORD_SETTING} no arquivo {}. Guardaremos uma cópia da configuração atual fora do projeto. A senha não será exibida.",
        file_name(source)
    )
}

/// The text of "Corrigir conexão?" when the project's password is empty.
pub(super) fn fix_text(user: &str, source: &Path) -> String {
    format!(
        "A senha do banco neste projeto está vazia. Vamos criar uma senha para o usuário {user} e gravá-la em {PASSWORD_SETTING} no arquivo {}. Guardaremos uma cópia da configuração atual fora do projeto. Outros projetos que usam esse usuário podem precisar atualizar a conexão.",
        file_name(source)
    )
}

/// The card's reason when the password cannot be written safely.
pub(super) fn impediment(source: &Path) -> String {
    format!(
        "O PostgreSQL precisa de uma senha para este projeto. Não foi possível gravá-la com segurança em {}. Confira o motivo em Detalhes.",
        file_name(source)
    )
}

fn file_name(source: &Path) -> String {
    source
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| display_path(source))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn requirement(engine: DatabaseEngine, source: &Path) -> DatabaseRequirement {
        DatabaseRequirement {
            source: source.to_path_buf(),
            engine,
            host: Some("127.0.0.1".into()),
            port: Some(5432),
            compose_service: None,
        }
    }

    /// A disposable project folder with its `.env`, next to a folder for the private copies.
    struct Scratch(PathBuf);

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn project(env: &str) -> (Scratch, PathBuf) {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let folder = std::env::temp_dir().join(format!(
            "lcp-t048-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        fs::create_dir_all(folder.join("projeto")).unwrap();
        let file = folder.join("projeto").join(".env");
        fs::write(&file, env).unwrap();
        (Scratch(folder), file)
    }

    fn copies_of(env: &Path) -> PathBuf {
        env.parent().unwrap().parent().unwrap().join("copias")
    }

    fn write_in_scratch(env: &Path) -> Result<String, String> {
        let copies = copies_of(env);
        write_generated_password_with(env, |file, contents| {
            database_ui::keep_private_copy_in(&copies, file, contents)
        })
    }

    #[test]
    fn only_postgresql_with_an_empty_password_needs_one() {
        let (_folder, env) = project(
            "DB_CONNECTION=pgsql\nDB_HOST=127.0.0.1\nDB_PORT=5432\nDB_DATABASE=loja\nDB_USERNAME=loja\nDB_PASSWORD=\n",
        );
        let postgres = requirement(DatabaseEngine::PostgreSql, &env);
        assert!(needs_generated_password(
            &postgres,
            &read_credentials(&postgres)
        ));
        // MySQL and MariaDB accept an empty password: nothing changes for them (CA-6).
        for engine in [DatabaseEngine::MySql, DatabaseEngine::MariaDb] {
            let other = requirement(engine, &env);
            assert!(!needs_generated_password(&other, &read_credentials(&other)));
        }
        // A password already set keeps the current flow (CA-6).
        fs::write(
            &env,
            "DB_CONNECTION=pgsql\nDB_DATABASE=loja\nDB_USERNAME=loja\nDB_PASSWORD=segredo\n",
        )
        .unwrap();
        assert!(!needs_generated_password(
            &postgres,
            &read_credentials(&postgres)
        ));
        // A password written with a variable is not empty, and is never replaced (CA-4).
        fs::write(
            &env,
            "DB_CONNECTION=pgsql\nDB_DATABASE=loja\nDB_USERNAME=loja\nDB_PASSWORD=${SENHA}\n",
        )
        .unwrap();
        assert!(!needs_generated_password(
            &postgres,
            &read_credentials(&postgres)
        ));
    }

    #[test]
    fn a_file_the_app_cannot_change_safely_is_refused_with_the_reason() {
        let (_folder, env) = project("DB_DATABASE=loja\nDB_USERNAME=loja\nDB_PASSWORD=\n");
        assert_eq!(generated_password_refusal(&env, false), None);
        let tracked = generated_password_refusal(&env, true).unwrap();
        assert!(tracked.contains("está no Git"), "{tracked}");
        fs::write(&env, "DB_PASSWORD=\nDB_PASSWORD=\n").unwrap();
        assert!(generated_password_refusal(&env, false).is_some());
        fs::write(&env, "DB_PASSWORD=${SENHA}\n").unwrap();
        let variable = generated_password_refusal(&env, false).unwrap();
        assert!(variable.contains("variável"), "{variable}");
        assert!(generated_password_refusal(&env.with_file_name("config.yml"), false).is_some());
    }

    #[test]
    fn the_password_goes_only_to_its_line_with_a_private_copy() {
        let original =
            "APP_NAME=Loja\r\nDB_CONNECTION=pgsql\r\nDB_PASSWORD=\r\nCACHE_STORE=file\r\n";
        let (_folder, env) = project(original);
        let password = write_in_scratch(&env).unwrap();
        assert!(password.len() >= 43);
        let written = fs::read_to_string(&env).unwrap();
        assert_eq!(
            written,
            original.replace("DB_PASSWORD=\r\n", &format!("DB_PASSWORD={password}\r\n"))
        );
        let postgres = requirement(DatabaseEngine::PostgreSql, &env);
        assert_eq!(read_credentials(&postgres).password_for_setup(), password);
        assert!(!needs_generated_password(
            &postgres,
            &read_credentials(&postgres)
        ));
        // Two projects never get the same password.
        let (_other_folder, other) = project("DB_PASSWORD=\n");
        assert_ne!(write_in_scratch(&other).unwrap(), password);
        // The copy keeps the file as it was, outside the project (CA-5).
        let copies: Vec<_> = fs::read_dir(copies_of(&env))
            .unwrap()
            .map(|entry| fs::read_to_string(entry.unwrap().path()).unwrap())
            .collect();
        assert_eq!(copies, vec![original.to_owned()]);
    }

    #[test]
    fn the_texts_name_the_file_and_never_a_password() {
        let env = Path::new("C:/projetos/loja/.env");
        assert_eq!(
            prepare_paragraph(env),
            "A senha do banco neste projeto está vazia. O LocalCodePilot vai criar uma senha e gravá-la em DB_PASSWORD no arquivo .env. Guardaremos uma cópia da configuração atual fora do projeto. A senha não será exibida."
        );
        assert_eq!(
            fix_text("loja", env),
            "A senha do banco neste projeto está vazia. Vamos criar uma senha para o usuário loja e gravá-la em DB_PASSWORD no arquivo .env. Guardaremos uma cópia da configuração atual fora do projeto. Outros projetos que usam esse usuário podem precisar atualizar a conexão."
        );
        assert_eq!(
            impediment(env),
            "O PostgreSQL precisa de uma senha para este projeto. Não foi possível gravá-la com segurança em .env. Confira o motivo em Detalhes."
        );
    }
}
