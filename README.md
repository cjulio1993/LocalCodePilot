# LocalCodePilot

<p align="center">
  <img src="assets/branding/logo.svg" alt="LocalCodePilot" width="600">
</p>

> Clique em **Iniciar** e o projeto sobe. Sem decorar comandos, sem procurar porta, sem abrir terminal.
>
> Click **Start** and your project is up. No commands to remember, no ports to hunt, no terminal to open.

**Versão candidata à 1.0 para Windows / release candidate for Windows.** Esta versão ainda pode receber correções antes da 1.0. / This version may still get fixes before 1.0.

[Português](#português) · [English](#english)

---

## Português

### O que é

O LocalCodePilot é um aplicativo para desenvolvedores, do júnior ao especialista, que encontra os projetos do seu computador e cuida de rodá-los por você:

- **Encontra seus projetos sozinho** e reconhece a linguagem e o framework de cada um.
- **Prepara o que falta:** instala as dependências do projeto. No Windows, quando a linguagem nem está instalada, oferece instalá-la com um clique para Python, PHP, Java, Node.js, Bun, Go, Dart, Clojure (com `deps.edn`), Haskell (com `stack.yaml`), Zig, Ruby, Julia, Perl, R, Lua, Deno, Elixir, Swift, Scala, COBOL, Fortran, Pascal, Assembly, Common Lisp, D, Nim, OCaml, Ada, Erlang, Groovy e Prolog. Nas outras linguagens, o cartão diz qual programa instalar.
- **Inicia, mostra o endereço e abre o site.** Se algo der errado (uma porta ocupada, um programa que fechou), diz o motivo em português e oferece **Tentar de novo**. Em **Detalhes técnicos**, "Por que este diagnóstico?" mostra a regra aplicada e o que o app encontrou; o que ele não verificou aparece como "não verificado", sem causa presumida ([regras e precedência](docs/DETALHES-TECNICOS.md#diagnóstico-do-cartão-regras-e-precedência)). Para pedir suporte, **Exportar diagnóstico**, também em **Detalhes técnicos**, salva um arquivo `.json` com o estado, a regra, o que foi encontrado, os comandos, os requisitos e os bancos. O arquivo não leva logs, `.env` nem manifestos; senhas, tokens, chaves, usuário e senha em endereços e caminhos pessoais são mascarados, e o que ainda parecer sensível é omitido. A máscara cobre formatos conhecidos ([formato do arquivo](docs/DETALHES-TECNICOS.md#exportar-diagnóstico)): confira o arquivo antes de compartilhá-lo. Se o app ficar lento ou parar de responder, o arquivo `lentidao.log`, na pasta de configurações (no Windows, `%APPDATA%\LocalCodePilot`), mostra quanto tempo cada etapa levou, sem caminhos nem nomes de projetos; envie-o junto.
- **Também cuida de containers** (Docker e Podman), com proteção para um projeto não mexer nos containers de outro.
- **Testa o banco de dados do projeto** com os dados de acesso dele e, no Windows, prepara o servidor de banco quando falta (veja [Bancos de dados](#bancos-de-dados)).

Tudo roda no seu computador. O app não envia seus projetos para lugar nenhum, e nada é instalado sem você ver o plano e confirmar.

### Baixar e instalar

**Windows 10/11 (64 bits).** Na página de [releases](https://github.com/cjulio1993/LocalCodePilot/releases):

- **Instalador (`LocalCodePilotSetup-<versão>-windows-x64.exe`; até a alpha 8, `...-windows-x64-setup.exe`), recomendado.** Instala o app e cria o atalho no Menu Iniciar. Quando você usa **Atualizar agora**, o app roda o instalador da nova versão em segundo plano, e a lista de programas do Windows passa a mostrar a versão certa. O outro `.exe` da release (`LocalCodePilot-<versão>-windows-x64.exe`) é o arquivo que a cópia portátil usa para se atualizar; não o abra direto. Aberto assim, o app não se atualiza sozinho, e **Baixar atualização** leva ao instalador.
- **Zip (portátil).** Extraia e execute `LocalCodePilot.exe`, sem instalar.

**Se você usa a Alpha 8 ou a Alpha 9:** o app avisa a nova versão; use **Atualizar agora**. Se a atualização não concluir, baixe o instalador ou o zip na [página de releases](https://github.com/cjulio1993/LocalCodePilot/releases). Na Alpha 9 instalada pelo instalador, **Atualizar agora** troca só o executável, e a lista de programas do Windows continua mostrando a Alpha 9; para a lista mostrar a versão certa, rode o instalador da Alpha 10 uma vez. A partir da Alpha 10, a atualização roda o instalador oficial.

**Se você usa a Alpha 7:** baixe o instalador ou o zip. O botão **Atualizar agora** da Alpha 7 não conclui a atualização.

**Windows: confira o arquivo antes de abrir.** As versões atuais não têm assinatura de código, e o SmartScreen pode mostrar "O Windows protegeu o computador".

1. Baixe o instalador ou o zip pela [página oficial de releases](https://github.com/cjulio1993/LocalCodePilot/releases).
2. Na mesma release, abra o `SHA256SUMS.txt` e encontre o SHA-256 publicado para **o mesmo arquivo** que você baixou.
3. Abra o PowerShell na pasta do arquivo e execute `Get-FileHash -Algorithm SHA256 -LiteralPath '.\NOME-DO-ARQUIVO'`, trocando `NOME-DO-ARQUIVO` pelo nome do instalador ou do zip baixado.
4. Compare o valor em `Hash` com o SHA-256 da release. Se forem diferentes, **não execute o arquivo**: apague o download e baixe de novo pela página oficial. Se não encontrar o SHA-256 desse arquivo, não prossiga.
5. Só se os valores coincidirem e você confiar na origem, abra o arquivo. Se o SmartScreen aparecer, clique em **Mais informações** e depois em **Executar assim mesmo**.

**macOS (experimental).** Há um pacote universal (Intel e Apple Silicon) para testes; a validação em Mac real ainda está em andamento. Veja [docs/README-MACOS.txt](docs/README-MACOS.txt).

### Primeiros passos

1. **Abra o app.** Em **Projetos**, ele mostra o que encontrou nas pastas comuns do computador. Use **Adicionar pasta** se seus projetos estiverem em outro lugar. Se um dispositivo ou uma pasta de rede estiver indisponível, a pasta continua na lista de busca; reconecte-a e use **Atualizar**. Se algumas pastas não puderem ser examinadas, a lista pode ficar incompleta; confira os caminhos em **Detalhes** no aviso de Projetos e tente a busca novamente após corrigir o acesso. A busca não entra em pastas de programas instalados (como `Program Files` e `%LOCALAPPDATA%\Programs`), a não ser que você adicione uma delas. Arquivos soltos numa pasta adicionada (como dois `.php` ou um `index.html`) não escondem os projetos das subpastas. Uma pasta com um único arquivo de entrada conhecido (`main.py`, `app.py`, `main.rb`, `Main.java`, `main.pl`, `main.lua`, `main.jl`, `app.R` e similares) é um projeto, e a busca continua nas subpastas dela. Já uma pasta que é um projeto (com `.git` ou um arquivo como `package.json`) não tem as subpastas examinadas, para que as partes de um mesmo projeto não apareçam separadas; se houver outros projetos nelas, **Projetos** avisa "A busca parou em {pasta} porque ela foi reconhecida como projeto. Pode haver outros projetos nas subpastas." e oferece **Procurar também nas subpastas**, que vale para aquela pasta.
2. **Escolha um projeto.** Cada linha da lista mostra o estado do projeto, o que falta para prepará-lo e qual é o próximo passo. Dependências ainda não instaladas aparecem como **Parado**; falhas de instalação ou execução aparecem como **Com problema**. O próximo passo é:
   - **Preparar ambiente**, quando falta a linguagem;
   - **Iniciar**, quando o app reconhece o projeto: se faltarem dependências, ele mostra o plano e pede confirmação antes de instalar; depois continua o início.

   Se dois projetos têm o mesmo nome, a linha mostra também o trecho da pasta que os diferencia.
3. **Clique no botão.** Na primeira execução de um comando do projeto, confira a pasta e o comando antes de confirmar. A confirmação volta se o comando efetivo mudar. Para instalações, confira também o plano apresentado. **Iniciar** containers não pede confirmação (a proteção contra conflito de nomes do Compose continua valendo); **Parar** e as outras ações de containers mostram a pasta, o motor (Docker ou Podman) e o que será afetado antes de rodar.
4. **Use o projeto.** Quando o site responde, a linha mostra o endereço, que abre o site; na página do projeto há também **Abrir site**. **Ver logs** mostra a saída do programa, e **Parar** encerra tudo o que o projeto abriu. Os logs salvos ficam no computador por até 30 dias, com senhas e tokens em formatos conhecidos trocados por `••••`; **Limpar histórico**, em Configurações, apaga todos. A saída ao vivo continua completa: confira se há dados pessoais antes de colar logs num relato público.

Se um dia não for possível ler seus projetos e configurações, o app guarda os arquivos e restaura sozinho a última cópia válida. Sem cópia válida, ele começa com as configurações padrão e avisa que alguns dados podem estar ausentes; **Abrir pasta** mostra os arquivos guardados, e o aviso continua em **Configurações** até você clicar em **Entendi**. A busca de projetos refaz só a lista de projetos, não favoritos, histórico, comandos personalizados nem confirmações.

Clique no nome de um projeto para abrir a **página do projeto**: **Resumo** (estado, motivo e a ação principal), **O que roda** (cada processo e container, com porta, **Ver logs** e **Detalhes**), **Banco de dados**, **Logs** e **Detalhes técnicos**. O **Resumo** fica fixo no topo enquanto o resto da página rola (em janelas baixas, rola junto). Parar o projeto não para um banco de dados que outros projetos podem usar: o aviso diz "Projeto parado. O banco de dados continua rodando.", e **Parar o banco de dados** fica na seção Banco de dados (enquanto o projeto inicia, só em **Detalhes técnicos**). Durante o preparo, a linha do banco mostra a mesma etapa do Resumo. Com vários serviços, **Ver logs** do Resumo abre o serviço que serve o site; os outros ficam em **O que roda**. Enquanto a confirmação das migrations está aberta, o projeto aparece como **Iniciando**, com "Aguardando sua confirmação para rodar as migrations."; **Cancelar** (ou Esc, ou fechar a janela) deixa o projeto **Parado**, com o banco rodando e nenhum serviço iniciado, e **Iniciar** retoma de onde parou. Com mais de um projeto esperando, as confirmações aparecem uma de cada vez, e cada projeto continua esperando a sua.

**Projetos** é a tela inicial: uma lista em linhas, como uma tabela, com Projeto, Estado (e o motivo), Endereço e a ação de cada projeto à direita (**Parar** quando roda; senão a próxima ação, como **Iniciar** ou **Preparar ambiente**), além de **Detalhes**. Os filtros **Com problema**, **Rodando** e **Parado** mostram só esses projetos; clicar de novo no filtro mostra todos. Quando nada aparece, a lista oferece **Mostrar todos** (filtro) ou **Limpar busca** (busca). A ordem não muda quando um projeto inicia ou para: favoritos primeiro, depois pelo nome. A barra lateral tem **Projetos**, **Ambiente**, **Ajuda** e **Configurações**. Abra um projeto para ver o que roda, o banco de dados, os logs e os detalhes técnicos. A busca de Projetos encontra o projeto pelo nome ou pela pasta e também pelo serviço, pela porta ("3000") ou pelo container, e diz o que encontrou ("Encontrado: serviço start · porta 3000"). Com o Docker ou o Podman parado, os containers dele não entram na busca, e o app avisa. Ctrl+F (Cmd+F no Mac) leva o cursor à busca, e Esc limpa o texto. Projetos mostra os projetos encontrados e os **ambientes de projetos** criados por você. Cada ambiente reúne projetos já encontrados, na ordem escolhida (**Criar ambiente**, com **Subir** e **Descer**). **Iniciar** percorre essa ordem, um projeto por vez, e só passa ao próximo quando o atual está rodando; se um projeto falhar, ou se você cancelar a confirmação dele, os seguintes não iniciam. Num projeto sem porta, como um worker, o app só sabe que o processo está rodando, e diz isso: "Processo em execução; prontidão do serviço não verificada.". **Parar** atua somente nos projetos iniciados por essa execução do ambiente: o que já rodava antes continua rodando. **Ambiente**, na barra lateral, é outra coisa: mostra os recursos deste computador, o que ele tem, em dois grupos: **Controlado pelo LocalCodePilot** (os motores Docker e Podman, com **Iniciar** ali mesmo e a confirmação de sempre, e os bancos de dados dos projetos) e **Encontrado neste computador** (containers que não são de um projeto da lista, só com **Ver logs**, e as linguagens). A página **Ajuda**, dentro do app, explica cada estado e o que fazer em cada caso.

### Linguagens e projetos

O que acontece ao clicar em **Iniciar**. A tabela descreve o comportamento do app; a validação de ponta a ponta de cada linguagem não foi repetida nesta release. Na auditoria de 2026-11-25, Node.js e sites HTML foram executados no Windows 11; as demais linhas têm testes automatizados e validações de versões anteriores.

| Projeto | O app inicia com | O app prepara |
| --- | --- | --- |
| Node.js / JavaScript (npm, pnpm, Yarn, Bun) | o script de desenvolvimento (`dev`, `start`…) | as dependências |
| PHP, Laravel, Lumen | o servidor do PHP ou `artisan serve` | o Composer, o `.env` e a chave do Laravel |
| Python, Flask, Django | o `app.py`/`main.py` ou `runserver` | o ambiente virtual e as dependências |
| Java e Kotlin (Maven, Gradle, Spring Boot, Ktor) | o wrapper do projeto (`mvnw`, `gradlew`) | o próprio Gradle/Maven baixa as dependências |
| .NET (ASP.NET, Blazor, console) | `dotnet run` | o `dotnet` restaura os pacotes |
| Ruby (Rails, Rack, Sinatra) | `bin/rails server`, `rackup` ou `ruby app.rb` | `bundle install` dentro do projeto |
| Go | `go run` | o Go baixa os módulos |
| Rust | `cargo run` | o Cargo baixa as dependências |
| Dart e Flutter (web e Windows) | `dart run` ou `flutter run` | as dependências do `pub` |
| Deno | as tarefas do `deno.json` | o Deno baixa as dependências |
| Elixir (Phoenix) | `mix phx.server` | Hex, Rebar e `mix deps.get` |
| Swift | `swift run` | o ambiente do Visual Studio no Windows (precisa do Build Tools com C++) |
| Scala (sbt, Play) | `sbt run` | o sbt baixa as dependências |
| Clojure (`deps.edn`) | `bb clojure -M:run` | **instala o Babashka** se faltar |
| Haskell (Stack) | `stack run` | **instala o Stack**, baixa o compilador e compila |
| Haskell (só Cabal, com um executável) | `cabal run` | o Cabal baixa as dependências e compila |
| Clojure com Leiningen (`project.clj` com `:main`) | `lein run` | o Leiningen baixa as dependências |
| Perl, Lua, R, Julia | o arquivo de entrada (`main.pl`, `main.lua`, `main.R`, `main.jl`… ou o único arquivo da linguagem na pasta); um `app.R` com Shiny abre como site | — |
| Prolog (SWI-Prolog) | o `main.pl` com `:- initialization(...)` (`swipl main.pl`) ou com um predicado `main` (`swipl -g main -t halt main.pl`); quando o `.pl` pode ser Perl ou Prolog, o cartão oferece **Escolher linguagem** e guarda a escolha no projeto | no Windows, **instala** o SWI-Prolog pelo winget |
| C/C++ com CMake, Meson ou Visual Studio (`.vcxproj`, ou `.sln` com um único projeto executável, no Windows) | configura, compila e executa o programa; a pasta de compilação fica fora do projeto (o Visual Studio compila com o MSBuild instalado, em Debug) | **instala o CMake ou o Meson** se faltar; sem compilador C/C++, **Preparar ambiente** o instala no Windows (Visual Studio Build Tools 2022 com C++, da Microsoft, pelo winget, com permissão de administrador) e abre o instalador das ferramentas de linha de comando da Apple no macOS; no Linux, o cartão diz qual pacote instalar (por exemplo, `build-essential`) |
| Zig | `zig build run` | **instala o Zig** se faltar |
| Racket, Common Lisp (SBCL), OCaml, Erlang (`escript`), Groovy | roda o arquivo de entrada (`main.rkt`, `main.lisp`, `main.ml`, `main.erl`, `main.groovy`… ou o único arquivo da linguagem na pasta) | no Windows, **instala** o SBCL, o Erlang/OTP e o Groovy (com o Java 21) pelo winget, e o OCaml pelo MSYS2; o Racket ainda não: o cartão diz para instalá-lo |
| Kotlin sem Gradle | compila o arquivo de entrada (`main.kt`… ou o único `.kt` da pasta, com os outros `.kt` da pasta) com o `kotlinc` num `.jar` fora do projeto e executa com o `java` | o app ainda não instala o Kotlin: o cartão diz para instalá-lo |
| D (DMD), Nim, Ada (GNAT) | compila o arquivo de entrada (`main.d` ou `app.d`, `main.nim`, `main.adb`…) numa pasta fora do projeto e executa o programa | no Windows, **instala** o DMD pelo winget, e o Nim e o GNAT pelo MSYS2 |
| COBOL, Fortran, Pascal, Assembly (NASM) | compila o arquivo de entrada (`main.cob`, `main.f90`, `main.pas`, `main.asm`… ou o único arquivo da linguagem na pasta) e executa o programa; a pasta de compilação fica fora do projeto | no Windows, **instala** o GnuCOBOL, o gfortran e o NASM com o GCC pelo MSYS2 (o pacote `MSYS2.MSYS2` do winget e o `pacman`), e o Free Pascal pelo winget, com permissão de administrador |
| Sites HTML e projetos sem framework | um servidor local (ou `java Main.java`, ou o servidor do PHP) | — |
| Containers (Docker, Podman, Compose) | `compose up` com todos os perfis (`--profile`), escolhendo o motor; com vários arquivos Compose no projeto (um na raiz e outro no frontend, por exemplo), sobe um depois do outro. Lê `include:`, override e `COMPOSE_FILE` do `.env`. Se um serviço cair logo depois de iniciar, tenta de novo uma vez só com os que caíram. **Parar** de um projeto com vários ambientes para todos, com uma única confirmação. Em Outras ações, **Reconstruir** refaz a imagem de um serviço e o atualiza, junto com os serviços que usam a mesma imagem (como os workers de uma API). Num monorepo em que o Compose faz o build das pastas dos serviços, essas pastas rodam no container, e a linguagem não precisa estar instalada na máquina | não instala Docker/Podman; pode ligar o motor instalado após confirmação |
| C/C++ com um único Makefile que tem uma única regra `run` (macOS e Linux) | `make run`; a confirmação mostra as regras que ele executa (os pré-requisitos de `run` e o próprio `run`) | o `make` e o compilador precisam estar instalados |
| Outras linguagens (C/C++ com Makefile sem alvo `run`, ou no Windows…) e projetos com mais de uma entrada possível | o comando que você definir uma vez; o cartão diz por que precisa dele | — |

Quando Python, PHP, Java, Node.js, Bun, Go, Dart, Clojure (com `deps.edn`), Haskell (com `stack.yaml`), Zig, Ruby, Julia, Perl, R, Lua, Deno, Elixir (com o Erlang), Swift, Scala (com o sbt), COBOL, Fortran, Pascal, Assembly, Common Lisp, D, Nim, OCaml, Ada, Erlang, Groovy ou Prolog não está instalado, **Preparar ambiente** usa o `winget` do Windows. Nas demais linguagens da tabela, instale a linguagem antes: o cartão diz o que fazer (por exemplo, "O LocalCodePilot ainda não instala Kotlin. Instale Kotlin e use Atualizar."). Nas linhas em negrito, a instalação foi validada de ponta a ponta. Para Python, Java, PHP, Node.js, Go e Dart, a instalação pelo app é conferida numa máquina Windows limpa da CI. Para Ruby, Julia, Perl, R, Lua, Deno, Elixir, Swift, Scala, COBOL, Fortran, Pascal, Assembly, Common Lisp, D, Nim, OCaml, Ada, Erlang, Groovy e Prolog, a CI confere, numa máquina Windows limpa, os mesmos pacotes e etapas que o app usa: instala, encontra o programa com a versão instalada e roda um programa de teste.

### Bancos de dados

O LocalCodePilot lê o banco de dados do projeto no `.env` (`DB_CONNECTION`, `DB_HOST`, `DB_PORT`, `DB_DATABASE`, `DB_USERNAME`, `DB_PASSWORD`; ou `DATABASE_URL`, como em Prisma, Symfony e Rails; ou os nomes de Node `DB_CLIENT`/`DB_DIALECT`/`DB_TYPE`, `DB_NAME`, `DB_USER`, `DB_PASS`) ou no `wp-config.php` e testa a conexão com esses dados de acesso. Uma `DATABASE_URL` com opções que mudam o login (como `sslmode`) não é testada: o projeto inicia, e o cartão diz que a conexão não foi verificada; Detalhes técnicos lista as opções. O cartão só mostra **Banco de dados conectado.** depois que o banco aceita o login do projeto; uma porta aberta ou um container ativo não bastam. Se o banco impede o início, o projeto fica **Parado** ou **Com problema**, com o motivo por escrito.

| Situação | O que o app faz |
|---|---|
| PostgreSQL, MySQL ou MariaDB neste computador, no **Windows** | **Iniciar** prepara um servidor só deste computador (`127.0.0.1`). Na primeira vez, a confirmação **Preparar banco de dados para este projeto?** mostra o download, o espaço necessário, o banco e o usuário que serão criados. O pacote é uma versão fixada e conferida por SHA-256; a senha de administração fica no Gerenciador de Credenciais do Windows. |
| SQL Server neste computador, no **Windows** | Com o Docker ou o Podman prontos, **Iniciar** pode criar um container do SQL Server 2022 Developer (gratuito para desenvolvimento e teste). Você precisa marcar que leu e aceita os termos de licença da Microsoft; o app nunca aceita por você. Sem Docker nem Podman prontos, o projeto leva a **Ambiente**, onde o motor é ligado. |
| Servidor que você já tem, na porta do projeto | Só o login é testado. O app não cria banco nem usuário, não altera o servidor e não oferece **Parar** para ele. |
| Serviço do Compose (como `db`) | Fica no fluxo de **Containers**, com as mesmas proteções contra conflito de nomes. O cartão mostra "Container ativo; conexão não verificada."; nenhum outro servidor é preparado. |
| Banco em outro computador | Não recebe preparo nem mudança. **Testar conexão**, em **Detalhes técnicos**, testa o login só quando você pede. |
| **macOS e Linux** | O login do projeto é testado com PostgreSQL, MySQL, MariaDB e SQL Server. **Iniciar** prepara o MySQL (macOS 15+ e Linux x86_64) e o MariaDB (Linux x86_64) com o pacote oficial, após confirmação. No macOS e no Linux, Iniciar prepara PostgreSQL local em container com Docker ou Podman, após confirmação. A imagem oficial é fixada por digest, a porta fica restrita a 127.0.0.1 e os dados permanecem num volume do motor. MariaDB no macOS e MySQL/MariaDB no Linux ARM são preparados em container com Docker ou Podman, após confirmação. A imagem oficial é fixada por digest, a porta fica restrita a 127.0.0.1 e os dados permanecem num volume do motor de containers. |
| SQLite com arquivo dentro do projeto | O app cria a pasta e o arquivo quando faltam e confere a integridade. Se reconhecer migrations pendentes do projeto, pede confirmação antes de executá-las e só então inicia o projeto. |

**Onde ficam os dados.** Os servidores preparados no Windows guardam os dados em `%LOCALAPPDATA%\LocalCodePilot\bancos` (no macOS e no Linux, na pasta de dados do app); o SQL Server, e o PostgreSQL no macOS e no Linux, guardam num volume do Docker ou do Podman. Ao fechar o app, o LocalCodePilot tenta encerrar os servidores e containers que preparou, inclusive durante o primeiro preparo. Se algum continuar rodando, avisa na próxima abertura; os dados permanecem e voltam no próximo **Iniciar**.

**Cancelar o preparo.** Durante o preparo do banco, **Cancelar o preparo** fica no Resumo do projeto e na linha dele em Projetos. O pedido aparece na hora ("Cancelando o preparo…") e vale ao fim da etapa atual; um download em andamento para, e o arquivo parcial é apagado. O app para o servidor ou o container que ligou nesta tentativa, sem apagar nada: o pacote, o servidor preparado e, se já criados, o banco e o usuário do projeto ficam guardados para o próximo **Iniciar**, e **Detalhes técnicos** diz o que ficou. Um servidor que já rodava antes não é parado. O projeto fica **Parado**, com "Preparo cancelado. Você pode iniciar novamente."; se o que foi ligado nesta tentativa não parar, fica **Com problema**, e **Iniciar** espera até ele ser parado.

**Alterar dados de conexão.** Na seção **Banco de dados** da página do projeto, corrige o nome do banco, o usuário e a senha no arquivo do projeto (`.env`, `.env.local` ou `wp-config.php`) quando a edição for segura. O app confirma as chaves, guarda uma cópia protegida fora do projeto e testa a conexão novamente; **Desfazer a alteração** devolve a configuração anterior se o arquivo não mudou depois. A senha atual não é exibida nem alterada quando a nova senha fica em branco; a gravação de senha é bloqueada se o arquivo estiver rastreado pelo Git. Valores que vêm de variável ou que não podem ser alterados com segurança ficam para edição manual.

**Correções.** Quando for seguro, o cartão oferece uma saída, sempre com confirmação e com um novo teste do login antes de iniciar: **Usar outra porta** (muda só `DB_PORT` e guarda uma cópia do `.env` na pasta do LocalCodePilot, fora do projeto), **Corrigir conexão** (só no servidor do LocalCodePilot) ou **Criar banco novo** (os dados anteriores ficam guardados). **Detalhes técnicos** mostra onde está a configuração, o endereço testado, o usuário, o banco e o resultado; a senha nunca aparece.

**PostgreSQL sem senha.** Se `DB_PASSWORD` estiver vazio num projeto que usa PostgreSQL gerenciado pelo LocalCodePilot, o app pede confirmação para criar uma senha e gravá-la no arquivo do projeto. Guarda uma cópia da configuração fora do projeto e testa o login antes de iniciar. Se não puder alterar o arquivo com segurança, informa o motivo. A senha não aparece na interface nem nos logs. O PostgreSQL não aceita senha vazia; MySQL e MariaDB continuam aceitando.

Mais detalhes em [docs/DATABASES.md](docs/DATABASES.md).

### Limitações desta versão

- **Plataforma:** a validação de ponta a ponta foi feita no Windows 11. No macOS o pacote é experimental e ainda não foi testado num Mac real pela equipe. O Linux é coberto pelos testes automatizados no CI, sem pacote.
- **Assinatura:** os downloads ainda não têm assinatura digital (veja [Baixar e instalar](#baixar-e-instalar)).
- **Bancos de dados:** no macOS e no Linux, o preparo do servidor cobre o MySQL (macOS 15+ e Linux x86_64), o MariaDB (Linux x86_64) e o PostgreSQL em container (precisa do Docker ou do Podman instalado; o app liga o motor parado após confirmação, mas não o instala); o MariaDB no macOS e o MySQL/MariaDB no Linux ARM, sem pacote oficial verificável, são preparados em container, como o PostgreSQL. O SQL Server não é instalado direto no Windows (só em container), e a imagem funciona só em computadores x64. Para os formatos de migration reconhecidos (por enquanto, Laravel com banco neste computador ou SQLite dentro do projeto), **Iniciar** pede confirmação, mostra o progresso e só inicia o projeto após a conclusão. Falhas aparecem no cartão e em **Ver logs**. Migrations de Rails (`db:migrate`), Phoenix (`ecto.migrate`) e Django ainda não são reconhecidas. Bancos configurados por arquivos de Spring, Django (`settings.py`) e .NET ainda não são reconhecidos; SQLite por `DATABASE_URL` fica com o próprio projeto.
- **Formatos não cobertos:** C/C++ com Makefile ainda pede o comando de início no Windows, e no macOS e no Linux quando o Makefile não tem o alvo `run`, tem mais de uma regra `run`, usa `include`, ou quando a pasta tem mais de um Makefile (`Makefile` e `GNUmakefile`, por exemplo): o app não adivinha qual é o programa, e o cartão pede que você defina o comando de início. Projetos CMake, Meson ou Visual Studio com mais de um executável, e projetos Perl, Lua, R, Julia, Cabal ou Leiningen com mais de uma entrada possível (dois arquivos `.pl`, dois executáveis no `.cabal`) ou sem entrada também pedem, e o cartão explica o motivo. No Linux, o app não instala o compilador (exigiria `sudo`): o cartão diz qual pacote de desenvolvimento instalar e você usa **Atualizar** depois.
- **Containers:** o app não instala o Docker nem o Podman. Quando um deles está instalado e parado, **Iniciar** pergunta antes e liga o motor (no Linux, só o serviço do seu usuário; o serviço do sistema pede senha e continua com você).
- **Atualização pelo app:** quando há uma versão nova, você escolhe se quer atualizar. O LocalCodePilot verifica o download antes de instalar e, se a nova versão não abrir, tenta voltar à anterior. Durante a atualização, o app mostra as etapas Baixar, Verificar, Instalar e Reiniciar e a barra do download. Enquanto o app está fechado para atualizar, uma janela pequena, **Atualizando o LocalCodePilot**, acompanha a instalação e o reinício; fechar essa janela não interrompe a atualização, e o resultado aparece no app que reabre. Antes de baixar, ele confere a assinatura do projeto nos checksums da release e recusa a atualização se ela não conferir. Se algo falhar, o aviso diz o que aconteceu em linguagem simples, oferece **Tentar de novo** ou a página oficial da versão e guarda o erro original em **Detalhes técnicos**. Se houver projetos em execução, o app pergunta antes de fechar e encerrar os processos deles; **Agora não** mantém tudo rodando. O aviso também resume a novidade da versão numa linha ("O que há de novo: ..."), tirada das notas oficiais. Na primeira abertura depois de atualizar (pelo app ou à mão), **LocalCodePilot atualizado para {versão}** mostra uma vez até três novidades da versão, com **Ver notas completas** e **Fechar**; numa instalação nova, não aparece. As novidades vêm dentro do app e aparecem mesmo sem internet. Para vê-las de novo, use **Ver novidades** em Configurações > Atualizações, ao lado da versão instalada.

### Para desenvolvedores

O LocalCodePilot é escrito em Rust: um app desktop (`egui`) e uma CLI sobre o mesmo núcleo. Para compilar, você precisa do [rustup](https://rustup.rs/).

```powershell
cargo run                                   # abre o app desktop
cargo run -p localcodepilot-cli -- scan     # lista os projetos pela CLI
cargo test --workspace                      # testes
cargo clippy --workspace --all-targets -- -D warnings
```

O CI verifica advisories de segurança (RustSec) e licenças das dependências Rust com `cargo deny check advisories licenses`, conforme a política em [deny.toml](deny.toml). Para reproduzir localmente, instale `cargo-deny` e execute esse comando na raiz do repositório. Se a verificação falhar, consulte o pacote e o motivo no log do CI. Ela só aponta problemas já publicados no RustSec e não garante que as dependências estejam livres de falhas.

- **Como o app decide as coisas** (classificação, comandos, portas, containers, preparação do ambiente e atualização): [docs/DETALHES-TECNICOS.md](docs/DETALHES-TECNICOS.md).
- **Containers e conflitos de nome do Compose:** [docs/CONTAINERS.md](docs/CONTAINERS.md).
- **Bancos de dados:** [docs/DATABASES.md](docs/DATABASES.md).
- **Histórico de versões:** [CHANGELOG.md](CHANGELOG.md).
- **Contribuição:** antes de uma mudança grande, abra uma issue. Toda mudança de comportamento atualiza este README, o CHANGELOG e a Ajuda do app.

---

## English

### What it is

LocalCodePilot is an app for developers, from junior to expert, that finds the projects on your computer and takes care of running them for you:

- **Finds your projects on its own** and recognizes each one's language and framework.
- **Prepares what is missing:** installs the project's dependencies. On Windows, when the language itself is not installed, it offers to install it with one click for Python, PHP, Java, Node.js, Bun, Go, Dart, Clojure (with `deps.edn`), Haskell (with `stack.yaml`), Zig, Ruby, Julia, Perl, R, Lua, Deno, Elixir, Swift, Scala, COBOL, Fortran, Pascal, Assembly, Common Lisp, D, Nim, OCaml, Ada, Erlang, Groovy, and Prolog. For other languages, the card says which program to install.
- **Starts the project, shows its address, and opens the site.** When something goes wrong (a port in use, a program that closed), it tells you why and offers **Try again**. Under **Detalhes técnicos** (technical details), "Por que este diagnóstico?" (why this diagnosis) shows the rule that applied and what the app found; anything it did not check is shown as "não verificado" (not verified), never as a presumed cause ([rules and precedence](docs/DETALHES-TECNICOS.md#card-diagnosis-rules-and-precedence)). To ask for support, **Exportar diagnóstico** (export diagnosis), also under **Detalhes técnicos**, saves a `.json` file with the state, the rule, what was found, the commands, the requirements, and the databases. The file carries no logs, `.env` files, or manifests; passwords, tokens, keys, users and passwords in addresses, and personal paths are masked, and anything that still looks sensitive is left out. The masking covers known formats ([file format](docs/DETALHES-TECNICOS.md#export-diagnosis)): review the file before sharing it. If the app gets slow or stops responding, the `lentidao.log` file in the settings folder (on Windows, `%APPDATA%\LocalCodePilot`) shows how long each step took, without paths or project names; send it along.
- **Also handles containers** (Docker and Podman), with protection so one project does not touch another project's containers.
- **Tests the project's database** with the project's own credentials and, on Windows, prepares the database server when it is missing (see [Databases](#databases)).

Everything runs on your computer. The app does not send your projects anywhere, and nothing is installed before you see the plan and confirm it.

### Download and install

**Windows 10/11 (64-bit).** On the [releases](https://github.com/cjulio1993/LocalCodePilot/releases) page:

- **Installer (`LocalCodePilotSetup-<version>-windows-x64.exe`; up to alpha 8, `...-windows-x64-setup.exe`), recommended.** Installs the app and adds a Start menu shortcut. When you use **Update now**, the app runs the new version's installer in the background, so the Windows program list shows the right version. The other `.exe` on the release (`LocalCodePilot-<version>-windows-x64.exe`) is the file the portable copy uses to update itself; do not run it directly. Run that way, the app cannot update itself, and **Baixar atualização** (download update) takes you to the installer.
- **Zip (portable).** Extract it and run `LocalCodePilot.exe`, no install needed.

**If you use Alpha 8 or Alpha 9:** the app announces the new version; use **Update now**. If the update does not complete, download the installer or zip from the [releases page](https://github.com/cjulio1993/LocalCodePilot/releases). On an Alpha 9 installed with the installer, **Update now** replaces only the executable, and the Windows program list keeps showing Alpha 9; to make the list show the right version, run the Alpha 10 installer once. Starting with Alpha 10, the update runs the official installer.

**If you use Alpha 7:** download the installer or zip. Alpha 7's **Update now** button does not complete the update.

**Windows: verify the file before opening it.** Current releases are not code signed, and SmartScreen may show "Windows protected your PC".

1. Download the installer or zip from the [official releases page](https://github.com/cjulio1993/LocalCodePilot/releases).
2. On the same release, open `SHA256SUMS.txt` and find the SHA-256 published for **the exact file** you downloaded.
3. Open PowerShell in the file's folder and run `Get-FileHash -Algorithm SHA256 -LiteralPath '.\FILE-NAME'`, replacing `FILE-NAME` with the name of the downloaded installer or zip.
4. Compare `Hash` with the SHA-256 on the release. If they differ, **do not run the file**: delete the download and download it again from the official releases page. If you cannot find the SHA-256 for that file, do not proceed.
5. Only if the values match and you trust the source, open the file. If SmartScreen appears, click **More info** and then **Run anyway**.

**macOS (experimental).** A universal package (Intel and Apple Silicon) is available for testing; validation on a real Mac is still in progress. See [docs/README-MACOS.txt](docs/README-MACOS.txt).

### Getting started

1. **Open the app.** **Projects** lists what it found in the usual folders. Use **Add folder** if your projects live elsewhere. If a drive or a network folder is unavailable, it stays in the search list, marked **Indisponível** (unavailable); reconnect it and use **Atualizar** (refresh). If some folders cannot be read, the list may be incomplete: **Projects** says "Não foi possível examinar {n} pastas. A lista de projetos pode estar incompleta." (some folders could not be read; the project list may be incomplete), and **Detalhes** lists them; fix the access and search again. The search does not go into folders of installed programs (such as `Program Files` and `%LOCALAPPDATA%\Programs`) unless you add one yourself. Loose files in an added folder (such as two `.php` files or an `index.html`) do not hide the projects in its subfolders. A folder with a single known entry file (`main.py`, `app.py`, `main.rb`, `Main.java`, `main.pl`, `main.lua`, `main.jl`, `app.R`, and similar) is a project, and the search goes on in its subfolders. A folder that is a project itself (with `.git` or a file such as `package.json`) does not have its subfolders searched, so the parts of one project are not listed apart; when they hold other projects, **Projects** says "A busca parou em {pasta} porque ela foi reconhecida como projeto. Pode haver outros projetos nas subpastas." (the search stopped in that folder because it was recognized as a project; its subfolders may hold other projects) and offers **Procurar também nas subpastas** (search the subfolders too), which applies to that folder.
2. **Pick a project.** Each row of the list shows the project's state, what is missing to prepare it, and the next step. Dependencies not installed yet appear as **Parado** (stopped); failed installs or runs appear as **Com problema** (needs attention). The next step is:
   - **Prepare environment** when the language is missing;
   - **Start** when the app recognizes the project: if dependencies are missing, it shows the plan and asks before installing them, then goes on with the start.

   When two projects share a name, the row also shows the part of the folder that tells them apart.
3. **Click the button.** The first time a project command runs, check the folder and the command before you confirm. The confirmation comes back if the effective command changes. For installs, also check the plan shown. **Start** for containers does not ask for confirmation (the Compose name-conflict protection still applies); **Stop** and the other container actions show the folder, the engine (Docker or Podman) and what will be affected before they run.
4. **Use the project.** When the site answers, the card shows its address and **Open site**. **View logs** shows the program's output, and **Stop** ends everything the project opened. Saved logs stay on the computer for up to 30 days, with passwords and tokens in known formats replaced by `••••`; **Limpar histórico** (Clear history), in Settings, deletes them all. The live output stays complete: check it for personal data before pasting logs into a public report.

If your projects and settings ever cannot be read, the app keeps the files and restores the last valid copy on its own. Without a valid copy, it starts with the default settings and warns that some data may be missing; **Abrir pasta** (Open folder) shows the kept files, and the notice stays in Settings until you click **Entendi** (Got it). The project scan rebuilds only the project list, not favorites, history, custom commands or confirmations.

Click a project's name to open its **page**: **Resumo** (summary: state, reason, and the main action), **O que roda** (what runs: each process and container, with port, **Ver logs** and **Detalhes**), **Banco de dados** (database), **Logs**, and **Detalhes técnicos** (technical details). The **Resumo** stays at the top while the rest of the page scrolls (in short windows, it scrolls too). Stopping the project does not stop a database other projects may use: the notice says "Projeto parado. O banco de dados continua rodando." (project stopped; the database keeps running), and **Parar o banco de dados** (stop the database) is in the database section (while the project starts, only in **Detalhes técnicos**). While the database is prepared, its row shows the same step as the Resumo. With several services, the Resumo's **Ver logs** opens the service that serves the site; the others are in **O que roda**. While the migrations confirmation is open, the project shows **Iniciando** (starting), with "Aguardando sua confirmação para rodar as migrations." (waiting for your confirmation to run the migrations); **Cancelar** (cancel), Esc, or closing the window leaves the project **Parado** (stopped), with the database running and no service started, and **Iniciar** picks up where it stopped. With more than one project waiting, the confirmations show one at a time, and each project keeps waiting for its own.

**Projetos** (projects) is the start page: one list in rows, like a table, with project, state (and the reason), address, and each project's action on the right (**Parar** (stop) while it runs; otherwise the next step, such as **Iniciar** (start) or **Preparar ambiente** (prepare environment)), plus **Detalhes**. The **Com problema**, **Rodando**, and **Parado** filters show only those projects; clicking the filter again shows all. When nothing shows, the list offers **Mostrar todos** (show all, for a filter) or **Limpar busca** (clear search). The order does not change when a project starts or stops: favorites first, then by name. The sidebar has **Projetos** (projects), **Ambiente** (environment), **Ajuda** (help), and **Configurações** (settings). Open a project to see what runs, its database, its logs, and the technical details. The Projects search finds a project by name or folder and also by service, port ("3000"), or container, and says what it found ("Encontrado: serviço start · porta 3000"). With Docker or Podman stopped, its containers are not in the search, and the app says so. Ctrl+F (Cmd+F on a Mac) moves the cursor to the search, and Esc clears it. Projects shows the projects found and the **ambientes de projetos** (project environments) you create. Each one gathers projects already found, in the order you choose (**Criar ambiente**, create environment, with **Subir** and **Descer**, move up and down). **Iniciar** (start) goes through that order, one project at a time, and moves on only once the current one is running; if a project fails, or you cancel its confirmation, the next ones do not start. For a project without a port, such as a worker, the app only knows the process is running, and says so: "Processo em execução; prontidão do serviço não verificada." (process running; service readiness not verified). **Parar** (stop) acts only on the projects started by that run of the environment: whatever was already running keeps running. **Ambiente** (environment), in the sidebar, is something else: it shows this computer's resources, what it has, in two groups: **Controlado pelo LocalCodePilot** (controlled by LocalCodePilot: the Docker and Podman engines, with **Iniciar** (start) right there and the usual confirmation, and the projects' databases) and **Encontrado neste computador** (found on this computer: containers that belong to no listed project, with only **Ver logs** (view logs), and the languages). The **Help** page inside the app explains each state and what to do.

### Languages and projects

What happens when you click **Start**. The table describes app behavior; end-to-end validation of every language was not repeated for this release. In the 2026-11-25 audit, Node.js and HTML sites were run on Windows 11; the other rows have automated tests and validation from earlier versions.

| Project | The app starts it with | The app prepares |
| --- | --- | --- |
| Node.js / JavaScript (npm, pnpm, Yarn, Bun) | the development script (`dev`, `start`…) | the dependencies |
| PHP, Laravel, Lumen | PHP's server or `artisan serve` | Composer, `.env`, and the Laravel key |
| Python, Flask, Django | `app.py`/`main.py` or `runserver` | the virtual environment and dependencies |
| Java and Kotlin (Maven, Gradle, Spring Boot, Ktor) | the project's wrapper (`mvnw`, `gradlew`) | Gradle/Maven download the dependencies |
| .NET (ASP.NET, Blazor, console) | `dotnet run` | `dotnet` restores the packages |
| Ruby (Rails, Rack, Sinatra) | `bin/rails server`, `rackup`, or `ruby app.rb` | `bundle install` inside the project |
| Go | `go run` | Go downloads the modules |
| Rust | `cargo run` | Cargo downloads the dependencies |
| Dart and Flutter (web and Windows) | `dart run` or `flutter run` | the `pub` dependencies |
| Deno | the `deno.json` tasks | Deno downloads the dependencies |
| Elixir (Phoenix) | `mix phx.server` | Hex, Rebar, and `mix deps.get` |
| Swift | `swift run` | the Visual Studio environment on Windows (needs Build Tools with C++) |
| Scala (sbt, Play) | `sbt run` | sbt downloads the dependencies |
| Clojure (`deps.edn`) | `bb clojure -M:run` | **installs Babashka** if missing |
| Haskell (Stack) | `stack run` | **installs Stack**, downloads the compiler, and builds |
| Haskell (Cabal only, one executable) | `cabal run` | Cabal downloads the dependencies and builds |
| Clojure with Leiningen (`project.clj` with `:main`) | `lein run` | Leiningen downloads the dependencies |
| Perl, Lua, R, Julia | the entry file (`main.pl`, `main.lua`, `main.R`, `main.jl`… or the only file of that language in the folder); a Shiny `app.R` opens as a site | — |
| Prolog (SWI-Prolog) | the `main.pl` with `:- initialization(...)` (`swipl main.pl`) or with a `main` predicate (`swipl -g main -t halt main.pl`); when the `.pl` file could be Perl or Prolog, the card offers **Escolher linguagem** (choose language) and saves the choice in the project | on Windows, **installs** SWI-Prolog through winget |
| C/C++ with CMake, Meson or Visual Studio (`.vcxproj`, or a `.sln` with a single executable project, on Windows) | configures, builds, and runs the program; the build folder stays outside the project (Visual Studio builds with the installed MSBuild, in Debug) | **installs CMake or Meson** if missing; without a C/C++ compiler, **Preparar ambiente** installs it on Windows (Microsoft's Visual Studio Build Tools 2022 with C++, through winget, with administrator permission) and opens the Apple command line tools installer on macOS; on Linux, the card names the package to install (for example, `build-essential`) |
| Zig | `zig build run` | **installs Zig** if missing |
| Racket, Common Lisp (SBCL), OCaml, Erlang (`escript`), Groovy | runs the entry file (`main.rkt`, `main.lisp`, `main.ml`, `main.erl`, `main.groovy`… or the only file of that language in the folder) | on Windows, **installs** SBCL, Erlang/OTP, and Groovy (with Java 21) through winget, and OCaml through MSYS2; not Racket yet: the card says to install it |
| Kotlin without Gradle | compiles the entry file (`main.kt`… or the only `.kt` file in the folder, with the folder's other `.kt` files) with `kotlinc` into a `.jar` outside the project and runs it with `java` | the app does not install Kotlin yet: the card says to install it |
| D (DMD), Nim, Ada (GNAT) | compiles the entry file (`main.d` or `app.d`, `main.nim`, `main.adb`…) in a folder outside the project and runs the program | on Windows, **installs** DMD through winget, and Nim and GNAT through MSYS2 |
| COBOL, Fortran, Pascal, Assembly (NASM) | compiles the entry file (`main.cob`, `main.f90`, `main.pas`, `main.asm`… or the only file of that language in the folder) and runs the program; the build folder stays outside the project | on Windows, **installs** GnuCOBOL, gfortran, and NASM with GCC through MSYS2 (winget's `MSYS2.MSYS2` package and `pacman`), and Free Pascal through winget, with administrator permission |
| HTML sites and projects without a framework | a local server (or `java Main.java`, or PHP's server) | — |
| Containers (Docker, Podman, Compose) | `compose up` with every profile on (`--profile`), with your choice of engine; with several Compose files in the project (one at the root and one in the frontend, for example), it starts them one after the other. Reads `include:`, overrides and `COMPOSE_FILE` from `.env`. If a service falls right after starting, it tries once more with only the services that fell. **Stop** on a project with several environments stops them all, after a single confirmation. Under Outras ações (more actions), **Reconstruir** (rebuild) builds a service's image again and updates it, together with the services that use the same image (like an API's workers). In a monorepo where Compose builds the service folders, those folders run in their containers, and the language does not need to be installed on the machine | does not install Docker/Podman; can turn on an installed engine after you confirm |
| C/C++ with a single Makefile that has a single `run` rule (macOS and Linux) | `make run`; the confirmation shows the rules it runs (the prerequisites of `run` and `run` itself) | `make` and a compiler must be installed |
| Other languages (C/C++ with a Makefile without a `run` target, or on Windows…) and projects with more than one possible entry | the command you define once; the card says why it is needed | — |

When Python, PHP, Java, Node.js, Bun, Go, Dart, Clojure (with `deps.edn`), Haskell (with `stack.yaml`), Zig, Ruby, Julia, Perl, R, Lua, Deno, Elixir (with Erlang), Swift, Scala (with sbt), COBOL, Fortran, Pascal, Assembly, Common Lisp, D, Nim, OCaml, Ada, Erlang, Groovy, or Prolog is not installed, **Prepare environment** uses Windows' `winget`. For the other languages in the table, install the language first: the card says what to do (for example, "O LocalCodePilot ainda não instala Kotlin. Instale Kotlin e use Atualizar.": the app does not install Kotlin yet; install it and use Atualizar). Installation was validated end to end for the rows in bold. For Python, Java, PHP, Node.js, Go, and Dart, installation by the app is checked on a clean Windows machine in CI. For Ruby, Julia, Perl, R, Lua, Deno, Elixir, Swift, Scala, COBOL, Fortran, Pascal, Assembly, Common Lisp, D, Nim, OCaml, Ada, Erlang, Groovy, and Prolog, CI checks on a clean Windows machine the same packages and steps the app uses: it installs, finds the program with the installed version, and runs a test program.

### Databases

LocalCodePilot reads the project's database settings from `.env` (`DB_CONNECTION`, `DB_HOST`, `DB_PORT`, `DB_DATABASE`, `DB_USERNAME`, `DB_PASSWORD`; or `DATABASE_URL`, as in Prisma, Symfony and Rails; or the Node names `DB_CLIENT`/`DB_DIALECT`/`DB_TYPE`, `DB_NAME`, `DB_USER`, `DB_PASS`) or from `wp-config.php` and tests the connection with those credentials. A `DATABASE_URL` with options that change the login (such as `sslmode`) is not tested: the project starts, and the card says the connection was not verified; Detalhes técnicos lists the options. The card shows **Banco de dados conectado.** (database connected) only after the database accepts the project's login; an open port or a running container is not enough. When the database keeps the project from starting, the project shows **Parado** (stopped) or **Com problema** (needs attention), with the reason in words.

| Situation | What the app does |
|---|---|
| PostgreSQL, MySQL or MariaDB on this computer, on **Windows** | **Start** prepares a server for this computer only (`127.0.0.1`). The first time, the confirmation **Preparar banco de dados para este projeto?** (prepare a database for this project?) shows the download, the disk space needed, and the database and user it will create. The package is a pinned version checked by SHA-256; the admin password is kept in Windows Credential Manager. |
| SQL Server on this computer, on **Windows** | With Docker or Podman ready, **Start** can create a SQL Server 2022 Developer container (free for development and testing). You must tick that you have read and accept Microsoft's license terms; the app never accepts them for you. Without Docker or Podman ready, the project leads to **Ambiente** (environment), where the engine is turned on. |
| A server you already run, on the project's port | Only the login is tested. The app does not create a database or user, does not change the server, and does not offer **Stop** for it. |
| A Compose service (such as `db`) | It stays in the **Containers** flow, with the same name-conflict protections. The card shows "Container ativo; conexão não verificada." (container running; connection not verified); no other server is prepared. |
| A database on another computer | Nothing is prepared or changed. **Testar conexão** (test connection), under **Detalhes técnicos** (technical details), tests the login only when you ask. |
| **macOS and Linux** | The project's login is tested for PostgreSQL, MySQL, MariaDB and SQL Server. **Iniciar** (Start) prepares MySQL (macOS 15+ and Linux x86_64) and MariaDB (Linux x86_64) from the official package, after you confirm. On macOS and Linux, **Iniciar** prepares a local PostgreSQL in a container with Docker or Podman, after you confirm: the official image is pinned by digest, the port is limited to 127.0.0.1, and the data stays in an engine volume. MariaDB on macOS and MySQL/MariaDB on ARM Linux are prepared in a container with Docker or Podman the same way, after you confirm. |
| SQLite with the file inside the project | The app creates the folder and the file when missing and checks its integrity. If it recognizes pending migrations of the project, it asks before running them and only then starts the project. |

**Where the data lives.** Servers prepared on Windows keep their data in `%LOCALAPPDATA%\LocalCodePilot\bancos` (on macOS and Linux, in the app's data folder); SQL Server, and PostgreSQL on macOS and Linux, keep it in a Docker or Podman volume. When the app closes, LocalCodePilot tries to stop the servers and containers it prepared, even during a first preparation. If one keeps running, it tells you at the next launch; the data stays and comes back on the next **Start**.

**Cancelar o preparo** (cancel the preparation). While the database is prepared, **Cancelar o preparo** is in the project's Resumo and in its row in Projetos. The request shows at once ("Cancelando o preparo…", cancelling) and takes effect at the end of the current step; a download in progress stops, and its partial file is deleted. The app stops the server or container it turned on in this attempt and deletes nothing: the package, the prepared server and, if already created, the project's database and user are kept for the next **Start**, and **Detalhes técnicos** says what stayed. A server that was already running is not stopped. The project shows **Parado** (stopped), with "Preparo cancelado. Você pode iniciar novamente." (preparation cancelled; you can start again); if what was turned on in this attempt does not stop, it shows **Com problema** (needs attention), and **Start** waits until it is stopped.

**Alterar dados de conexão** (change connection data). In the project page's **Banco de dados** (database) section, it fixes the database name, the user, and the password in the project's file (`.env`, `.env.local`, or `wp-config.php`) when the edit is safe. The app confirms the keys, keeps a protected copy outside the project, and tests the connection again; **Desfazer a alteração** (undo the change) puts the previous settings back if the file has not changed since. The current password is never shown, and it is not changed when the new password is left empty; writing a password is blocked when the file is tracked by Git. Values that come from a variable or cannot be changed safely are left for manual editing.

**Fixes.** When it is safe, the card offers a way out, always with a confirmation and a new login test before starting: **Usar outra porta** (use another port: changes only `DB_PORT` and keeps a copy of `.env` in the LocalCodePilot folder, outside the project), **Corrigir conexão** (fix connection: only on LocalCodePilot's own server) or **Criar banco novo** (create a new database: the previous data is kept). **Detalhes técnicos** shows where the settings are, the address tested, the user, the database and the result; the password never appears.

**PostgreSQL without a password.** If `DB_PASSWORD` is empty in a project that uses a PostgreSQL managed by LocalCodePilot, the app asks for confirmation to create a password and write it in the project's file. It keeps a copy of the settings outside the project and tests the login before starting. If it cannot change the file safely, it says why. The password never appears in the interface or in the logs. PostgreSQL does not accept an empty password; MySQL and MariaDB still do.

More in [docs/DATABASES.md](docs/DATABASES.md).

### Limitations in this version

- **Platform:** end-to-end validation was done on Windows 11. The macOS package is experimental and has not been tested on a real Mac by the team yet. Linux is covered by automated tests in CI, with no package.
- **Signing:** downloads are not digitally signed yet (see [Download and install](#download-and-install)).
- **Databases:** on macOS and Linux, preparing the server covers MySQL (macOS 15+ and Linux x86_64), MariaDB (Linux x86_64) and PostgreSQL in a container (Docker or Podman must be installed; the app turns a stopped engine on after you confirm, but does not install it); MariaDB on macOS and MySQL/MariaDB on ARM Linux, which have no verifiable official package, are prepared in a container, like PostgreSQL. SQL Server is not installed directly on Windows (container only), and its image runs only on x64 computers. For the migration formats it recognizes (for now, Laravel with a database on this computer or SQLite inside the project), **Iniciar** (Start) asks first, shows the progress and starts the project only after they finish. Failures show on the card and in **Ver logs** (View logs). Rails (`db:migrate`), Phoenix (`ecto.migrate`) and Django migrations are not recognized yet. Databases configured through Spring, Django (`settings.py`) and .NET files are not recognized yet; SQLite through `DATABASE_URL` is left to the project itself.
- **Formats not covered:** C/C++ with a Makefile still asks for the start command on Windows, and on macOS and Linux when the Makefile has no `run` target, has more than one `run` rule, uses `include`, or when the folder has more than one Makefile (`Makefile` and `GNUmakefile`, for example): the app does not guess which one is the program, and the card asks you to define the start command. CMake, Meson or Visual Studio projects with more than one executable, and Perl, Lua, R, Julia, Cabal or Leiningen projects with more than one possible entry (two `.pl` files, two executables in the `.cabal`) or with none also ask, and the card says why. On Linux, the app does not install the compiler (it would need `sudo`): the card names the development package to install, and you use **Atualizar** afterwards.
- **Containers:** the app does not install Docker or Podman. When one of them is installed and stopped, **Iniciar** (Start) asks first and turns the engine on (on Linux, only your user's service; the system service asks for a password and stays with you).
- **In-app update:** when a new version is available, you choose whether to update. LocalCodePilot verifies the download before installing and, if the new version does not open, tries to go back to the previous one. While updating, the app shows the download, verify, install, and restart steps and a download progress bar. While the app is closed for the update, a small **Atualizando o LocalCodePilot** ("updating LocalCodePilot") window follows the installation and the restart; closing it does not stop the update, and the outcome shows in the app when it reopens. Before downloading, it checks the project's signature on the release checksums and refuses the update if it does not match. If something fails, the notice says what happened in plain language, offers **Tentar de novo** (try again) or the official release page, and keeps the original error under **Detalhes técnicos** (technical details). If projects are running, the app asks before closing and ending their processes; **Agora não** (not now) keeps everything running. The notice also sums up what is new in one line ("O que há de novo: ..."), taken from the official release notes. On the first start after an update (in the app or by hand), **LocalCodePilot atualizado para {versão}** ("LocalCodePilot updated to {version}") shows up to three highlights of the version once, with **Ver notas completas** (full notes) and **Fechar** (close); it never shows on a fresh install. The highlights ship inside the app, so they show even offline. To see them again, use **Ver novidades** (see what's new) in Configurações > Atualizações, next to the installed version.

### For developers

LocalCodePilot is written in Rust: a desktop app (`egui`) and a CLI on the same core. To build it, you need [rustup](https://rustup.rs/).

```powershell
cargo run                                   # opens the desktop app
cargo run -p localcodepilot-cli -- scan     # lists projects from the CLI
cargo test --workspace                      # tests
cargo clippy --workspace --all-targets -- -D warnings
```

CI checks Rust dependency security advisories (RustSec) and licenses with `cargo deny check advisories licenses`, following the policy in [deny.toml](deny.toml). To reproduce locally, install `cargo-deny` and run that command from the repository root. If the check fails, see the CI log for the package and reason. It only reports issues already published in RustSec and does not guarantee the dependencies are free of flaws.

- **How the app decides** (classification, commands, ports, containers, environment setup, and updates): [docs/DETALHES-TECNICOS.md](docs/DETALHES-TECNICOS.md).
- **Containers and Compose name conflicts:** [docs/CONTAINERS.md](docs/CONTAINERS.md).
- **Databases:** [docs/DATABASES.md](docs/DATABASES.md).
- **Release history:** [CHANGELOG.md](CHANGELOG.md).
- **Contributing:** before a large change, open an issue. Every behavior change updates this README, the CHANGELOG, and the in-app Help.

## License

MIT. See [LICENSE](LICENSE).

## Code signing policy

See [CODE_SIGNING_POLICY.md](CODE_SIGNING_POLICY.md).
