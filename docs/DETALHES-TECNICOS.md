# LocalCodePilot: detalhes técnicos / technical details

Este documento guarda o detalhamento técnico que antes ficava no README: como o app classifica projetos, escolhe comandos e portas, controla containers, prepara o ambiente e se atualiza. O README traz a visão para o público geral; aqui ficam as regras para quem quer entender ou contribuir.

This document keeps the technical detail that used to live in the README: how the app classifies projects, picks commands and ports, controls containers, prepares the environment, and updates itself. The README gives the general-public view; the rules live here for those who want to understand or contribute.

[Português](#português) · [English](#english)

---

## Português

Este documento descreve a versão `1.0.0-rc.3`.

**Windows:** os pacotes da `1.0.0-rc.3` para Windows 10/11 x64 são o instalador (`LocalCodePilotSetup-1.0.0-rc.3-windows-x64.exe`) e o ZIP portátil, que ficam na [página de releases](https://github.com/cjulio1993/LocalCodePilot/releases) quando a versão é publicada. Antes de abrir um arquivo, compare o SHA-256 dele com o `SHA256SUMS.txt` da mesma release; os arquivos ainda não têm assinatura digital. Quem usa a Alpha 8 ou a Alpha 9 pode usar **Atualizar agora**; se a atualização não concluir, instale pelo instalador ou pelo ZIP. Na Alpha 9 instalada pelo instalador, **Atualizar agora** troca só o executável, e a lista de programas do Windows continua mostrando 0.4.0-alpha.9; a partir da Alpha 10, a atualização roda o instalador oficial. Quem usa a Alpha 7 deve instalar pelo instalador ou pelo ZIP.

**macOS (experimental):** a Alpha 10 inclui um DMG universal para Intel e Apple Silicon, para testes em Macs reais. O app usa assinatura ad hoc e não é notarizado. Veja [docs/README-MACOS.txt](README-MACOS.txt).
### O que é o LocalCodePilot?

O LocalCodePilot pretende reunir os projetos, runtimes, processos, portas e serviços de desenvolvimento da máquina em um único lugar. Em vez de exigir que cada projeto seja cadastrado manualmente, a aplicação procura projetos automaticamente e identifica suas tecnologias por meio dos arquivos presentes em cada diretório.

O projeto oferece duas interfaces sobre o mesmo núcleo:

- Uma aplicação desktop nativa, construída com `egui` e `eframe`.
- Uma CLI para descoberta, inspeção e automação pelo terminal.

A interface não é o produto inteiro. As regras de domínio ficam em um core independente, que poderá ser reutilizado futuramente por desktop, CLI, daemon ou integrações remotas.

### Como funciona

Ao iniciar a aplicação, o LocalCodePilot:

1. Consulta locais comuns de projetos na máquina.
2. Percorre esses diretórios em segundo plano.
3. Ignora pastas de dependências, builds, metadados de arquivos compactados e ambientes virtuais.
4. Reconhece a raiz de repositórios Git, projetos com manifesto e pastas locais com arquivos de código.
5. Detecta os runtimes e comandos disponíveis e monta um catálogo compartilhado pelo desktop e pela CLI.

Diretórios como `.git`, `node_modules`, `target`, `vendor`, `dist`, `build`, `.venv` e `venv` não são examinados. A profundidade da busca também é limitada para evitar varreduras excessivas.

### O que já funciona

- Aplicação desktop nativa em Rust.
- Dashboard com projetos descobertos automaticamente.
- Varredura de diretórios executada fora da thread da interface.
- Detecção de Rust, Node.js, PHP, Python e Java.
- Reconhecimento experimental de Go, Dart, Flutter e sites estáticos.
- Reconhecimento de projetos locais sem Git ou manifesto por extensões de código.
- Identificação da raiz de repositórios e suporte inicial a monorepos.
- Busca de projetos no catálogo.
- Prevenção de caminhos duplicados.
- Configuração, adição, remoção e persistência das pastas de busca.
- Três projetos modificados mais recentemente na visão geral.
- Abertura da pasta de um projeto no Visual Studio Code.
- Informações básicas do sistema e uso de memória.
- Iniciais do usuário do computador geradas automaticamente na interface.
- Cartões de projeto responsivos ao espaço disponível na janela.
- CLI com comandos `status`, `scan`, `inspect`, `containers` e `databases`.
- Interface com ícones Phosphor.
- Página de ajuda integrada com tutorial de primeiros passos e orientações para diagnóstico.
- Estrutura modular baseada em Cargo workspace.

### Usar o desktop

1. **Projetos** é a tela inicial. Revise as pastas de busca, adicione outras se necessário e use **Atualizar** para refazer a descoberta. A busca encontra o projeto pelo nome ou pela pasta e também pelo serviço, pela porta ou pelo container.
2. Cada linha mostra o tipo, o estado (Rodando, Parado, Iniciando ou Com problema), o motivo, o endereço e a ação do momento: **Parar** quando roda; senão preparar o ambiente, instalar dependências ou **Iniciar**. Quando algo falha ao iniciar, a linha mostra o motivo; **Detalhes** abre a página do projeto.
   - **Espera pela porta:** um servidor que fica 30 segundos sem abrir a porta e sem escrever nada no log vira **Com problema** ("O servidor não respondeu na porta 3000 a tempo."). Cada linha nova no log renova esses 30 segundos. Comandos que compilam antes de rodar (`go run`, `cargo run`, `dotnet run` e `watch`, Maven, Gradle, sbt, `swift run`, Mix, Cabal, Stack, `zig build`, `flutter run`, `dart run`, Leiningen, Clojure, Julia e `java Arquivo.java`) podem esperar em silêncio. O teto, para todos, é de 10 minutos desde o clique em **Iniciar**. Depois de 30 segundos, o motivo vira "Preparando o projeto. A primeira execução pode levar alguns minutos.". Outro programa na porta reservada continua sendo avisado em 30 segundos.
   - **Pastas com projetos rodando:** **Adicionar pasta**, **Atualizar**, remover ou restaurar pastas funcionam com projetos rodando. A nova busca mantém o estado, o PID e a porta dos processos ativos (rodando, iniciando ou compilando). Um projeto ativo que a busca não encontra mais, porque sua pasta saiu da busca, continua na lista com "Fora das pastas de busca" até parar e sai numa busca seguinte.
   - **Iniciar um processo só:** em **O que roda**, o **Iniciar** e o **Reiniciar** de um processo, num projeto com banco de dados, passam pelas mesmas etapas do **Iniciar** do projeto: teste do login do banco (com preparo ou início do servidor gerenciado) e confirmação das migrations pendentes. Depois, só aquele processo inicia. Em projetos sem banco, o processo inicia direto.
   - **Fechar o app:** os processos que o LocalCodePilot iniciou param quando ele fecha. Com algum rodando ou iniciando, fechar a janela abre "Fechar o LocalCodePilot?", com os nomes dos projetos ("O projeto loja vai parar ao fechar o LocalCodePilot.") e as ações **Cancelar** e **Parar projetos e fechar**. Se algum serviço do Compose de um projeto da lista estava rodando na última verificação, o modal acrescenta "Os containers do Compose continuarão rodando.": fechar o app não para containers. O reinício de uma atualização não pergunta de novo, porque a confirmação da atualização já lista os projetos.
3. Na página do projeto, **O que roda** mostra cada processo e cada container do projeto, com estado, porta, **Ver logs**, **Detalhes** e as ações; **Banco de dados**, **Logs** e **Detalhes técnicos** completam a página.
4. Num projeto com containers, **O que roda** mostra cada ambiente Compose com seus serviços e o estado de cada um. **Iniciar**, **Parar** e **Ver logs** ficam no ambiente; **Outras ações** valida o Compose, consulta o estado e controla cada container; **Detalhes técnicos** mostra imagem, portas, ID e o comando exato. Containers que não são de um projeto da lista ficam em **Ambiente**, em **Encontrado neste computador**, só com **Ver logs**.
5. **Ambientes de projetos**, no alto de Projetos, reúnem projetos já encontrados com um nome e uma ordem. **Iniciar** dispara o mesmo **Iniciar** de cada projeto (com as confirmações, o banco de dados, as migrations e a proteção de conflito do Compose de sempre), um por vez. O próximo só começa quando o atual está rodando: o site respondeu, ou o projeto está Rodando com a porta aberta há 5 segundos, ou, sem porta, com o processo vivo há 5 segundos ("Processo em execução; prontidão do serviço não verificada."). Um projeto Com problema, ou que volta a Parado sem nenhuma confirmação aberta (início cancelado ou processo que terminou sem erro), interrompe a sequência; o teto é de 15 minutos por projeto. Um projeto que já rodava fica fora do que **Parar** para. **Parar** para, na ordem inversa, só os projetos que aquela execução do ambiente levou de parado a rodando; projetos com Compose passam pela confirmação de containers de sempre, um de cada vez. Essa memória dura enquanto o app está aberto: depois de reabrir, o ambiente não oferece **Parar** até um novo **Iniciar**. Os ambientes ficam no estado do app (`ambientes_de_projetos`, com nome e caminhos dos projetos).
6. **Abrir aplicação** aparece quando existe uma URL local candidata. **Aplicação respondendo** requer uma resposta HTTP saudável; **serviços ativos** ou **containers ativos** não garantem que o site esteja funcionando.

O aplicativo salva localmente pastas de busca, favoritos, recentes, histórico dos serviços e logs recentes (até 200 linhas por serviço e 40 preparações com até 500 linhas). Os logs salvos com mais de 30 dias são apagados ao abrir o app, e **Limpar histórico**, em Configurações, apaga todos. Antes de gravar, e também em **Copiar logs** dos containers, valores em `NOME=valor` ou `NOME: valor` com `PASSWORD`, `PASSWD`, `TOKEN`, `SECRET` ou `KEY` no nome, em `Bearer valor` e em `esquema://usuario:senha@` viram `••••`. A saída ao vivo em **Ver logs** não é mascarada, e formatos fora dessa lista não são reconhecidos. A cópia de configurações feita antes de uma atualização não leva os logs. Ele não reinicia processos automaticamente ao abrir novamente. Atualizações do aplicativo são verificadas periodicamente; no Windows, um pacote compatível pode ser baixado e aplicado após validar a assinatura dos checksums e o SHA-256.

### Matriz de suporte atual

Reconhecer um projeto não significa que todo o fluxo de preparação, execução e abertura já esteja concluído. A matriz abaixo descreve o estado real da versão alpha:

| Ecossistema | Reconhece no projeto | Verifica no computador | Preparação assistida no Windows | Inicia | Abre no navegador |
| --- | --- | --- | --- | --- | --- |
| Rust / Cargo | Sim | Sim | Não | Sim | Sim, quando o programa é um servidor web |
| Node.js / JavaScript | Sim | Sim | Experimental | Sim | Sim |
| PHP (`php -S`) | Sim | Sim | Experimental | Sim | Sim |
| Laravel | Sim | Sim | Experimental | Sim, com `.env`, chave e tabelas SQLite preparados num projeto recém-clonado | Sim |
| Lumen | Sim | Sim | Experimental | Sim, com `.env` preparado num projeto recém-clonado | Sim |
| PHP com Compose | Sim | Docker/Podman instalados pelo usuário | Não instala o motor | Iniciar os serviços em O que roda, na página do projeto | Endereço provável, na página do projeto |
| Python (`app.py`, `main.py`) / Flask | Sim | Sim | Experimental | Sim | Sim |
| Django | Sim | Sim | Experimental | Sim | Sim |
| Java / Spring Boot com Maven wrapper | Sim | Sim | Experimental | Sim | Sim |
| Java / Spring Boot com Gradle wrapper | Sim | Sim | Experimental | Sim | Sim |
| Go (`go run .` ou `go run ./cmd/<nome>`) | Sim | Sim | Implementação inicial não validada | Sim | Sim, quando o programa é um servidor web |
| Dart (`bin/main.dart`, `bin/server.dart`, `bin/<pacote>.dart`) | Sim | Sim | Implementação inicial não validada | Sim | Sim, quando o programa é um servidor web |
| Flutter | Sim | Sim | Não | Sim: web (`web-server`, porta 4180) e Windows | Flutter web sim; o app desktop abre a própria janela |
| .NET (C#, F#) | Sim | Sim | Não | Sim (`dotnet run --project`) | Sim, na porta do `launchSettings.json` |
| Ruby (Rails, Rack, Sinatra) | Sim | Sim | Sim: **Preparar ambiente** instala o Ruby pelo winget; `bundle install` em `vendor/bundle` do projeto | Sim (`bin/rails server`, `rackup`, `ruby app.rb`) | Sim |
| Deno | Sim | Sim | Sim: **Preparar ambiente** instala o Deno pelo winget | Sim (`deno task dev` ou `deno run main.ts`) | Sim |
| Kotlin (Gradle: Ktor, Spring Boot, `application`) | Sim | Sim | Não; o Gradle baixa o compilador | Sim (`gradlew run` ou `bootRun`) | Sim |
| Kotlin sem Gradle (`main.kt`) | Sim | Sim | Não: o cartão diz para instalar o Kotlin (não há pacote no winget) | Sim: `kotlinc main.kt <outros .kt da pasta> -include-runtime -d <pasta fora do projeto>/main.jar`, depois `java -jar` | Sim, quando o programa é um servidor web |
| Elixir (Phoenix, Mix) | Sim | Sim | Sim: **Preparar ambiente** instala o Erlang e o Elixir pelo winget; `mix deps.get`, com Hex e Rebar quando faltam | Sim (`mix phx.server` ou `mix run --no-halt`) | Sim |
| Swift (Swift Package Manager, Vapor) | Sim | Sim | Sim: **Preparar ambiente** instala o Swift pelo winget; no Windows, precisa do Visual Studio Build Tools com C++ | Sim (`swift run`, com o ambiente do Visual Studio montado pelo app) | Sim, quando o pacote é um servidor |
| Scala (sbt, Play) | Sim | Sim | Sim: **Preparar ambiente** instala o sbt pelo winget, e o sbt baixa as dependências | Sim (`sbt --server run`, ou `sbt run` no sbt 1.x) | Sim |
| Clojure (`deps.edn`) | Sim | Sim | Sim: **Preparar ambiente** instala o Babashka pelo winget (e o Java 17+, se faltar) | Sim (`bb clojure -M:run`) | Sim |
| Haskell (Stack) | Sim | Sim | Sim: **Preparar ambiente** instala o Stack pelo winget; **Instalar dependências** baixa o GHC e compila | Sim (`stack run`) | Sim, quando o programa é um servidor web |
| Zig | Sim | Sim | Sim: **Preparar ambiente** instala o Zig pelo winget | Sim (`zig build run`) | Sim, quando o programa é um servidor web |
| Perl, Lua, R, Julia | Sim | Sim | Sim: **Preparar ambiente** instala a linguagem pelo winget (Perl: Strawberry Perl; sem ele, o app usa o Perl do Git for Windows) | Sim, pelo arquivo de entrada (`main.pl`, `main.lua`, `main.R`/`app.R`, `main.jl`… ou o único arquivo da linguagem na pasta); `app.R` com Shiny abre como site (porta 3838) | Sim, quando o programa é um servidor web |
| Prolog (SWI-Prolog) | Sim, pelo conteúdo do `main.pl` (`:-` indica Prolog; `use strict`, `my $`, `sub` indicam Perl; na dúvida, o cartão pede a escolha, que fica salva no projeto e pode ser trocada em Detalhes técnicos) | Sim | Sim: **Preparar ambiente** instala o SWI-Prolog pelo winget | Sim, `swipl main.pl` com `:- initialization(...)` ou `swipl -g main -t halt main.pl` com um predicado `main` | Não |
| Racket, Common Lisp (SBCL), OCaml, Erlang, Groovy | Sim | Sim | Sim: **Preparar ambiente** instala o SBCL, o Erlang/OTP e o Groovy (com o Java 21) pelo winget, e o OCaml pelo MSYS2; o Racket ainda não (o pacote do winget não confere com o instalador) | Sim, pelo arquivo de entrada (`racket main.rkt`, `sbcl --script main.lisp`, `ocaml main.ml`, `escript main.erl`, `groovy main.groovy`) | Sim, quando o programa é um servidor web |
| D (DMD), Nim, Ada (GNAT) | Sim | Sim | Sim: **Preparar ambiente** instala o DMD pelo winget, e o Nim (com o GCC) e o GNAT pelo MSYS2 | Sim, pelo arquivo de entrada (`main.d` ou `app.d`, `main.nim`, `main.adb`): compila numa pasta fora do projeto e executa | Sim, quando o programa é um servidor web |
| COBOL, Fortran, Pascal, Assembly (NASM) | Sim | Sim | Sim: **Preparar ambiente** instala o GnuCOBOL, o gfortran e o NASM com o GCC pelo MSYS2 (`MSYS2.MSYS2` do winget e `pacman`), e o Free Pascal pelo winget | Sim, pelo arquivo de entrada (`main.cob`, `main.f90`, `main.pas`, `main.asm`… ou o único arquivo da linguagem na pasta): compila numa pasta fora do projeto e executa | Sim, quando o programa é um servidor web |
| Haskell só com Cabal, Clojure com Leiningen | Sim | Sim | Não | Sim (`cabal run` com um executável no `.cabal`; `lein run` com `:main`) | Sim, quando o programa é um servidor web |
| C/C++ com CMake ou Meson | Sim | Sim (CMake ou Meson; o compilador, não) | Sim: **Preparar ambiente** instala o CMake ou o Meson pelo winget | Sim, quando há um único executável: configura, compila e executa | Sim, quando o programa é um servidor web |
| C/C++ sem CMake nem Meson e qualquer outra linguagem | Sim, as da lista | Sim, as da lista | Não | Com o comando definido por você | Sim, quando o programa é um servidor web |
| Site estático / JavaScript sem framework | Sim | Requer um servidor local disponível | Não | Sim | Sim |
| Containers / Docker / Podman | Sim | Sim; não instala o motor | Não | Sim, com Docker ou Podman (escolha em "Iniciar com") | Sim, pelo endereço publicado, na página do projeto |

"Sim" em **Inicia** e **Abre no navegador** quer dizer validado de ponta a ponta no Windows 11 com um projeto de referência: instalar dependências, iniciar, encontrar a porta do próprio processo, receber resposta do site, parar, reiniciar e avisar quando outro programa ocupa a porta. No macOS e no Linux, os testes automáticos rodam a cada alteração; a validação de ponta a ponta no macOS acontece antes da publicação da Alpha 8.

"Reconhece no projeto" usa manifests e arquivos de código; uma linguagem que o aplicativo ainda não inicia precisa de um manifest ou de dois arquivos de código na mesma pasta. Um arquivo de entrada convencional sozinho também basta: `main.py`, `app.py`, `main.rb`, `app.rb`, `Main.java`, `main.pl`, `app.pl`, `script.pl`, `main.lua`, `main.R`, `app.R`, `main.jl`, `app.jl` e `run.jl`. A pasta vira projeto e a busca continua nas subpastas; nelas, arquivos soltos (como `tests/` com dois `.py`) não viram projeto, mas um manifest, `.git` ou outra entrada viram. Node, Go e Rust não entram nessa regra: seus projetos têm `package.json`, `go.mod` ou `Cargo.toml`. A linguagem também é reconhecida pela imagem de um serviço do Compose ou pelo `FROM` do Dockerfile (por exemplo, `python:3.12-slim`), e o cartão diz de onde ela veio: "nos arquivos do projeto" ou "na imagem do serviço api". Bancos, servidores web e outras imagens que não são de linguagem não contam.

"Verifica no computador" é a seção **Linguagens neste computador**, em Configurações: o aplicativo procura o programa de cada linguagem no `PATH` e nas pastas padrão de instalação, pergunta a versão com tempo limite de 10 segundos e mostra "Instalado · versão", "Instalado · Versão indisponível" ou "Não encontrado nos locais verificados"; os locais verificados e o caminho do programa ficam em Detalhes técnicos. O atalho `python.exe` da Microsoft Store, sem Python instalado por trás, conta como não encontrado. Nada é instalado por essa seção.

**Projetos sem framework.** Quando nenhum manifest ou framework indica como iniciar, o aplicativo usa o jeito mais simples que os arquivos permitem, sem pedir nada: um arquivo Java com `main` roda com `java Main.java`; uma pasta de páginas PHP sem `index.php` sobe com o servidor do PHP e uma página inicial que lista os arquivos; páginas HTML (na raiz, com qualquer nome, ou um `index.html` numa subpasta) abrem como site estático com a lista de arquivos. Projetos com containers continuam iniciando por eles.

**Arquivo de entrada.** Em Perl, Lua, R e Julia, sem framework nem manifesto que indique o comando, o aplicativo roda o arquivo de entrada só quando ele é inequívoco: um dos nomes usuais (`main`, `app`, `script` ou `run`, conforme a linguagem) ou o único arquivo da linguagem na pasta. Haskell só com Cabal usa `cabal run` quando o `.cabal` declara um único executável, e Clojure com Leiningen usa `lein run` quando o `project.clj` tem `:main`. Com mais de uma entrada possível, o aplicativo não escolhe: o cartão diz "Encontramos mais de uma forma de iniciar este projeto. Defina qual comando usar." e Detalhes técnicos lista as entradas possíveis. Um script de uma linguagem que o projeto não tem nunca é iniciado. Detalhes técnicos mostra, para cada comando detectado, o nome (com a linguagem), o comando efetivo e a pasta de execução.

**Compilar antes de executar (C/C++).** Num projeto CMake (`CMakeLists.txt`) ou Meson (`meson.build`) que declara um único executável (`add_executable` ou `executable`), **Iniciar** configura o projeto, compila esse alvo e executa o programa. A pasta de compilação fica fora do projeto, na pasta de cache do app (`%LOCALAPPDATA%\LocalCodePilot\builds` no Windows, `~/Library/Caches/LocalCodePilot/builds` no macOS, `~/.cache/localcodepilot/builds` no Linux), e a configuração só roda na primeira vez. Os comandos são `cmake -S <projeto> -B <pasta> -DCMAKE_RUNTIME_OUTPUT_DIRECTORY=<pasta>/bin` e `cmake --build <pasta> --target <alvo> --config Debug`, ou `meson setup <pasta> <projeto>` e `meson compile -C <pasta>`. A confirmação e Detalhes técnicos mostram as etapas e o programa; mudar o alvo pede nova confirmação. Enquanto compila, o cartão mostra "Compilando o projeto…" com **Ver logs** e **Parar** (que encerra a compilação); a saída da compilação aparece nos logs. Se a compilação falhar, o programa não é executado e o cartão mostra "Não foi possível compilar o projeto. Veja os logs.", com **Ver logs** e **Tentar de novo**. Com mais de um executável, o app não escolhe e Detalhes técnicos lista os alvos. Se faltar o CMake ou o Meson, **Preparar ambiente** instala pelo winget (no Windows); o compilador C/C++ (Visual Studio Build Tools com C++, GCC ou Clang) não é instalado pelo app.

**Definir comando de início.** Quando, mesmo assim, o aplicativo não encontra um comando, o cartão diz o que o **Iniciar** procura naquela linguagem, por exemplo "Nada para iniciar. Procuramos um main.py, app.py ou manage.py.", e oferece **Definir comando de início**. Cada dica corresponde a uma entrada que a detecção aceita. Nas linguagens sem uma entrada simples, o cartão diz "Nada para iniciar. Se você já sabe como executá-lo, defina o comando de início."; as linguagens reconhecidas ficam em Detalhes técnicos. A pessoa informa um nome, o programa (no `PATH`, dentro do projeto ou pelo caminho completo), os argumentos, a pasta de execução dentro do projeto e, se quiser, a porta; a janela mostra exatamente o que será executado. O comando roda sem terminal: `&&`, `|`, `;`, redirecionamentos e variáveis são recusados com a orientação de colocar o comando num script do projeto. Depois de salvo, o comando funciona como um detectado (iniciar, parar, logs, porta e **Abrir site**), o cartão mostra "Comando definido por você", e Detalhes técnicos permite editar, remover ou adicionar outro. Os comandos ficam salvos no estado do aplicativo e não podem ser alterados enquanto rodam.

O endereço do site vem do que o servidor escreve no log (`http://localhost:3000`) ou, quando ele não escreve, da porta em que o próprio processo, ou um processo filho, está ouvindo, consultada no sistema (no Windows, a tabela TCP; no macOS, `lsof`; no Linux, `lsof` ou `ss`). Assim, servidores como Express, Spring Boot ou um servidor Rust próprio aparecem com **Abrir site** mesmo sem imprimir o endereço. Se o servidor fecha porque a porta já está em uso, o cartão diz "Outro programa está usando a porta" e o log informa qual programa é.

No Windows, caminhos com mais de 260 caracteres fazem o `pip` e o Maven wrapper falharem ao instalar dependências. Prefira pastas de projeto curtas ou ative o suporte a caminhos longos do Windows.

### Classificação e execução

- Manifests e arquivos característicos do framework têm prioridade sobre extensões de arquivos isoladas.
- Repositórios Git com Flutter e outros projetos preservam os runtimes independentes na classificação, incluindo Dart, Node.js e Go.
- Um projeto PHP com HTML ou arquivos públicos continua sendo classificado como PHP e deve usar um servidor PHP, não o servidor de site estático.
- Gradle com `settings.gradle` e o build num subprojeto (o layout do `gradle init`, com `app/`): se a raiz não roda nada e só um subprojeto é aplicação (`application`, Ktor ou Spring Boot), Iniciar usa o wrapper da raiz com `:app:run` (ou `:app:bootRun`). Com mais de uma aplicação, o app pede o comando e lista os subprojetos em Detalhes técnicos ("Gradle: app, admin"). Arquivos com fim de linha CRLF e o plugin Kotlin pelo catálogo de versões (`alias(libs.plugins.kotlin.jvm)`) são reconhecidos.
- `laravel/framework` identifica Laravel e usa `php artisan serve`; `laravel/lumen-framework` identifica Lumen e usa `php -S localhost:8000 -t public`, pois o Lumen não oferece `artisan serve`.
- Um site PHP sem `artisan` e sem `index.php` na raiz, mas com `public/index.php` (Slim, Mezzio ou um front controller próprio), usa `php -S localhost:8000 -t public`.
- Um site estático só é criado a partir da raiz que contém o documento de entrada e quando não existe um backend ou framework com maior prioridade.
- Pastas internas como `public`, `web`, `dist` e `build` não devem virar projetos independentes quando pertencem a outra aplicação.
- Serviços web exibem uma URL quando ela é confirmada; aplicações de terminal devem permanecer acompanhadas pelos logs.
- Portas de sites estáticos são derivadas do caminho do projeto para reduzir conflitos e impedir que a URL de outro projeto seja reutilizada.
- Bancos PostgreSQL, MySQL, MariaDB, SQL Server e SQLite declarados em `.env`/`.env.local` aparecem no diagnóstico; portas locais são testadas sem expor credenciais. Veja [docs/DATABASES.md](DATABASES.md).
- Em projetos PHP, o `DB_HOST` literal em `wp-config.php` indica o destino MySQL. Quando o site tem Compose (na pasta do site, numa subpasta como `docker/` ou declarando a imagem do site em outra pasta do projeto), o aplicativo direciona o início aos containers: um nome como `db` só é resolvido na rede deles e aparece como banco em container, não como servidor remoto. A verificação de porta não confirma credenciais nem a existência do banco.
- Aplicações relacionadas que vivem em repositórios ou diretórios separados aparecem como projetos separados. Para iniciá-las juntas, crie um **ambiente de projetos**; o app não monta esses ambientes sozinho.

### Diagnóstico do cartão: regras e precedência

O estado, o motivo e a ação de cada cartão vêm da primeira regra verdadeira, nesta ordem. Quando duas condições valem ao mesmo tempo (por exemplo, um processo que falhou num projeto com o manifesto ilegível), vale a que vem antes. Em **Detalhes técnicos**, "Por que este diagnóstico?" mostra a regra e o que o app encontrou. Um fato que o app não verificou aparece como "não verificado", nunca como causa presumida.

| Ordem | Regra | Quando vale |
|---|---|---|
| 1 | Containers não iniciaram | o último Iniciar de um ambiente Compose do projeto falhou, mesmo depois da nova tentativa; vale mesmo com outros ambientes rodando |
| 2 | Projeto rodando | um processo do app ou um container do projeto está rodando |
| 3 | Preparação em andamento | uma instalação de dependências ou preparação do ambiente está rodando |
| 4 | Preparação falhou | a última preparação terminou com erro |
| 5 | Banco de dados em preparo | o banco do projeto está sendo preparado ou iniciado |
| 6 | Compilação em andamento | as etapas de compilação antes do programa estão rodando |
| 7 | Início em andamento | um processo está iniciando |
| 8 | Banco de dados impediu o início | o último início parou no banco de dados |
| 9 | Migrations falharam | a última execução das migrations terminou com erro |
| 10 | Consulta de versões em andamento | o plano de Preparar ambiente está sendo montado |
| 11 | Verificação do projeto em andamento | a primeira verificação do projeto não terminou |
| 12 | Processo parou com erro | um processo terminou com erro; a causa só é dita quando foi verificada |
| 13 | Manifesto ilegível | um manifesto existe, mas não pode ser lido |
| 14 | Projeto só com containers | há Compose e nenhum comando de processo |
| 15 | Linguagem do arquivo .pl a escolher | o arquivo `.pl` de entrada pode ser Perl ou Prolog e a pessoa ainda não escolheu |
| 16 | Sem comando de início | nenhuma entrada única foi encontrada |
| 17 | Pronto para iniciar | comandos encontrados e requisitos atendidos |
| 18 | Banco de dados parado | o servidor de banco do projeto não está rodando |
| 19 | Falta preparar o ambiente | falta linguagem, compilador, programa ou dependência |
| 20 | Requisito incompatível ou pendente | versão incompatível, extensão PHP ausente ou banco que recusa o projeto |

### Exportar diagnóstico

**Exportar diagnóstico**, em **Detalhes técnicos** de um projeto, abre "Salvar como" e grava, só depois da escolha, um arquivo JSON para suporte. Cancelar não cria arquivo. O app não envia o arquivo a lugar nenhum.

Campos (formato `localcodepilot-diagnostico`, versão 1):

| Campo | Conteúdo |
|---|---|
| `formato`, `versao_formato` | identificação do formato |
| `app.versao`, `app.sistema`, `app.arquitetura` | versão do LocalCodePilot, sistema e arquitetura |
| `projeto.nome` | nome do projeto, mascarado |
| `projeto.identificador` | 12 caracteres do SHA-256 da pasta: identifica o projeto sem revelar o caminho |
| `projeto.tecnologias` | tecnologias reconhecidas |
| `diagnostico.estado`, `diagnostico.motivo`, `diagnostico.regra` | o que o cartão mostra e a regra que decidiu (`motivo` é `null` quando o cartão não mostra motivo) |
| `diagnostico.encontrado` | o que o app encontrou; `"não verificado"` quando não há fato |
| `diagnostico.detalhes_tecnicos` | as linhas de Detalhes técnicos (processo, comando, código de saída) |
| `comandos` | nome, comando e pasta de cada comando; um comando com argumento sensível vira `"omitido: pode conter dado sensível"` |
| `requisitos` | linguagens, versões e programas, com a situação |
| `bancos` | motor, porta, `servidor` (`"este computador"`, `"outro computador"` ou `"não verificado"`) e se responde; nunca usuário, senha ou endereço |

**O que nunca entra:** logs (ao vivo ou salvos), conteúdo de `.env`, manifestos e arquivos de configuração, saída do Compose.

**Máscara**, aplicada a todo texto do arquivo:
- a pasta do projeto vira `<projeto>`, a pasta pessoal vira `<pasta pessoal>`, e `C:\Users\…`, `/Users/…` e `/home/…` viram `<usuário>`;
- em endereços (`esquema://usuário:senha@servidor`), usuário e senha saem, e um servidor que não é este computador vira `<servidor>`;
- `NOME=valor` e `NOME: valor` com senha, token, segredo ou chave no nome, `"password": "…"` em JSON, `Bearer …`, `Password=`, `Pwd=`, `User Id=` e `Uid=` em cadeias de conexão, e o valor depois de opções como `--token` viram `••••`;
- um texto que ainda pareça sensível (credencial num endereço sem esquema, chave privada) é omitido.

A máscara cobre esses formatos; outros podem passar. Por isso, o aviso pede para conferir o arquivo antes de compartilhá-lo.

### Containers: execução controlada (em validação)

A aba **Containers** detecta Dockerfile, Containerfile e manifests Compose e verifica Docker/Podman e o provedor Compose em segundo plano. Ela agrupa por projeto os serviços declarados e os containers que os motores informam: um container entra no projeto só quando o motor registrou a mesma pasta e o mesmo nome de ambiente Compose; os demais ficam em **Outros containers**. Cada serviço aparece como Rodando, Reiniciando, Pausado, Parado, Com problema (só quando o código de saída indica falha) ou Ainda não criado. **Parar** usa o motor em que o ambiente já está rodando. Quando o motor selecionado está disponível, o app pode validar a configuração, executar `up --detach`, `stop`, consultar o estado com `ps --all` no Docker ou `ps` no Podman, ler as 200 linhas mais recentes dos logs e construir um Dockerfile isolado. Cada ação mostra o comando e a pasta antes da confirmação, executa sem abrir console externo, mantém a saída numa área rolável e permite cancelamento; o limite por execução é de 30 minutos.

Na linha e na página de um projeto com containers, **Parar** abre a mesma confirmação quando cada ambiente rodando usa um único motor e é liberado pelas checagens: ela lista o que será parado e o que continuará rodando. O app passa todos os perfis ao Compose, então `compose stop` alcança todos os serviços do arquivo; só containers que não estão mais no arquivo continuam rodando. Com mais de um ambiente rodando, uma única confirmação, **Parar todos**, lista o que para em cada ambiente, e eles param um depois do outro. Em **Outras ações**, cada serviço cuja imagem o Compose constrói tem **Reconstruir**: `compose up --detach --build` com o serviço e os outros construídos do mesmo jeito (mesmo contexto, mesmo Dockerfile, mesmos argumentos de build e mesmo estágio `target`, como os workers de uma API num Dockerfile único com `ARG SERVICE`). A ação pede confirmação, que lista os serviços incluídos, e passa pela mesma proteção do Iniciar. Quando isso não pode ser afirmado, o botão diz **Escolher o que parar** e abre a página do projeto em O que roda. Ambiente e a abertura da página do projeto fazem a verificação completa; em Projetos e na página do projeto, a lista de containers é consultada a cada 30 segundos para manter o estado atualizado. Containers aparecem no projeto mesmo quando o Compose está numa subpasta ou registrou a pasta com outra grafia no Windows. No Podman, nome, portas e URLs são lidos do formato próprio do `podman ps`. Portas web publicadas no Compose ou no container geram URLs candidatas para o navegador; uma porta publicada não confirma a resposta da aplicação.

Para evitar que um projeto afete outro, o aplicativo identifica cada ambiente Compose pelo motor, pelo nome que o próprio provedor Compose resolve e pela pasta de origem dos containers. Se dois projetos resolvem o mesmo nome (como dois `docker/compose.yaml`), se há containers desse nome vindos de outra pasta, volumes sem origem confirmada ou não é possível confirmar, iniciar e parar ficam bloqueados, com explicação e um `name:` sugerido para copiar. Quando os containers do outro projeto estão rodando, **Parar containers do outro projeto** os para pelos IDs listados na confirmação, sem remover volumes, depois de conferir de novo que eles continuam os mesmos. Veja [docs/CONTAINERS.md](CONTAINERS.md).

O LocalCodePilot não instala Docker/Podman nem inicia a VM do motor. Quando um motor não está pronto, o cartão dele mostra **preparação guiada**: o que falta (WSL, instalação, motor parado, máquina Podman, provedor Compose), comandos oficiais com botão **Copiar** para o usuário rodar no terminal, links para a documentação e as condições de licença do Docker Desktop. Enquanto um motor está ausente, **Verificar motores e arquivos** relê o `PATH` do sistema, sem exigir reinício do app. `up` e `build` podem baixar ou construir imagens depois da confirmação. Arquivos Compose de override reconhecidos são enviados ao provedor na ordem exibida; a prévia local ainda não resolve variáveis, perfis, `include`, `extends` ou referências externas, portanto a validação efetiva fica a cargo do Compose. Um Dockerfile isolado oferece somente construção de imagem, pois o app não inventa nome, portas ou comando de execução. Os fluxos de comandos Docker e Podman são verificados automaticamente no CI com um projeto mínimo. No Windows 11, Docker Desktop passou pela interface com `config`, `up`, `ps`, logs, `stop`, build e cancelamento; Podman passou com `config`, `up`, `ps`, logs e `stop`, e o build passou pela CLI. Para compatibilidade com versões anteriores do `podman-compose`, o Podman usa `config` sem `--quiet` e `ps` sem `--all`. Confira [docs/CONTAINERS.md](CONTAINERS.md) e a CLI de diagnóstico `containers <pasta>`.

### Atualização pelo aplicativo

A alpha `0.4.0-alpha.5.1` corrige os avisos de atualização: cada sistema recebe somente releases com pacote compatível. Notificações incompatíveis em cache são descartadas. Quem usa alpha 5 deve instalar este pacote manualmente se o aviso de uma release exclusiva do macOS impedir a atualização integrada.

Quando uma release mais recente oferece o executável de atualização e `SHA256SUMS.txt`, o botão **Atualizar agora** confere primeiro a assinatura Ed25519 do `SHA256SUMS.txt` (`SHA256SUMS.txt.sig`) com a chave pública embutida no app, baixa o arquivo em segundo plano, confere o SHA-256, fecha o LocalCodePilot, substitui somente o executável e abre a nova versão. Um auxiliar temporário criado a partir do próprio app permite trocar o arquivo em uso; ele e os arquivos baixados são removidos depois da confirmação de inicialização.

Como a troca é protegida:

- O auxiliar espera o LocalCodePilot que o abriu terminar de fechar. Se o app não fechar em 90 segundos, nada é trocado.
- Antes da troca, os arquivos de configuração são copiados para `backups\antes-de-<versão>`, na pasta de configurações. Só a cópia mais recente fica guardada.
- O novo executável é copiado e verificado na pasta do app antes de dois renomes. Assim, a pasta nunca fica sem `LocalCodePilot.exe` durante a cópia. O executável anterior fica como `LocalCodePilot.update-backup.exe` até a nova versão confirmar que abriu.
- Um registro (`update-state.json`, na pasta de configurações) acompanha a atualização. Se ela for interrompida (por exemplo, o computador desligou), a próxima abertura conclui ou desfaz o que faltou e diz qual versão está em uso.
- Se a nova versão fechar ao iniciar, o executável e as configurações anteriores voltam, e o app reabre com a mensagem. A mensagem só diz que a versão anterior foi restaurada quando isso realmente aconteceu.
- Uma nova versão que demora a abrir (por exemplo, enquanto o antivírus a analisa) não é tratada como falha: ela própria conclui a atualização quando a janela abre.
- O resultado ("LocalCodePilot atualizado para a versão…" ou o motivo da falha) aparece ao abrir o app e fica visível por 12 segundos, sem ser substituído pelo aviso da busca de projetos.

O app escolhe somente o arquivo de nome exato `LocalCodePilot-<versão>-windows-x64.exe` e ignora o instalador. A partir da alpha 9, o instalador se chama `LocalCodePilotSetup-<versão>-windows-x64.exe`. Até a alpha 8, ele se chamava `LocalCodePilot-<versão>-windows-x64-setup.exe`, e a regra antiga, que aceitava qualquer `.exe` com esse prefixo, escolhia o instalador e recusava a atualização (#97). Com o nome novo, as versões alpha 7 e alpha 8 já instaladas também passam a escolher o arquivo certo.

Na cópia instalada pelo instalador, a atualização usa o próprio instalador oficial, para que a lista de programas do Windows e o desinstalador acompanhem a versão. O app trata a cópia como instalada quando há `unins000.exe` ao lado do executável **e** a entrada de desinstalação do instalador (`HKCU\...\Uninstall\{8B3C2F1E-6D4A-4C8E-9A51-3F2B7C1D9E40}_is1`) aponta `InstallLocation` para a mesma pasta; sem as duas condições, ou se a release não publicar o instalador, ela segue como portátil. O app baixa `LocalCodePilotSetup-<versão>-windows-x64.exe`, confere o SHA-256 em `SHA256SUMS.txt` (assinado com Ed25519) e, com o app fechado, o atualizador guarda uma cópia do executável e das configurações e roda `/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP- /NOCANCEL /NOCLOSEAPPLICATIONS /NORESTARTAPPLICATIONS /DIR=<pasta atual> /LOG=<preparação>\setup.log`. O instalador não fecha outros programas: outra cópia aberta do app faz a instalação falhar, em vez de ser encerrada com os projetos. Se ele terminar com código diferente de 0 (ou passar de 10 minutos), o atualizador confere o SHA-256 do executável da pasta, restaura a cópia se ele mudou, guarda o registro do instalador em `update-setup.log` nas configurações e reabre a versão anterior com **A instalação não foi concluída** (com **Tentar de novo**, **Ver página oficial da versão** e, em **Detalhes técnicos**, o código de saída e o caminho do registro). Se o instalador concluir e a versão nova não abrir, o executável e as configurações anteriores voltam como no fluxo portátil; os arquivos de apoio e a versão na lista de programas continuam os da versão nova, e a mensagem diz isso.

O download não tem limite de tempo total: uma conexão lenta que continua recebendo dados termina. Ele só falha como interrompido se passar 30 segundos sem receber nada ou se a conexão fechar antes do tamanho anunciado. O aviso de atualização e **Configurações > Atualizações** mostram as etapas **Baixar › Verificar › Instalar › Reiniciar** (a etapa atual tem um símbolo próprio e fica em negrito, sem depender só da cor). Durante o download aparecem a barra e "Baixando a atualização · 42% · 6,3 de 15,0 MB"; se o servidor não informa o tamanho, só "Baixando a atualização · 6,3 MB baixados", sem barra nem percentual. Depois que o arquivo chega, o app mostra **Verificando a atualização...** e, com o atualizador já iniciado, **Instalando a atualização...** por pouco mais de um segundo antes de fechar. A instalação acontece com o app fechado, e o atualizador mostra a janela **Atualizando o LocalCodePilot**, com as mesmas quatro etapas, um indicador de atividade e "Você pode fechar esta janela. A atualização continuará.": **Instalando a atualização...** enquanto troca o executável ou roda o instalador (ou **Aguardando o LocalCodePilot fechar...**, se o app levar mais de 3 segundos para fechar) e **Reiniciando o LocalCodePilot...** enquanto abre a versão nova e espera a confirmação. A janela não tem botões e nunca mostra sucesso nem falha: ela fecha sozinha, e o resultado aparece no app que reabre. Fechar a janela só a esconde; a atualização roda em outra thread e segue até o fim, e, se a janela não puder abrir, o atualizador segue sem ela. Pastas de preparação com mais de 24 horas, deixadas por tentativas interrompidas em `%TEMP%\LocalCodePilot\updates`, são removidas quando o app abre; pastas recentes e links não são tocados.

Quando algo falha, o aviso mostra primeiro o que aconteceu em linguagem simples e confirma que a versão atual continua funcionando; o erro original fica em **Detalhes técnicos**, com **Copiar erro técnico**. Falta de conexão ou resposta inesperada ao verificar mostra **Não foi possível verificar atualizações**; queda no download, **O download foi interrompido**; um problema neste computador (pasta sem permissão, disco), **Não foi possível preparar a atualização**. Esses três oferecem **Tentar de novo**. Checksum ausente ou diferente, assinatura inválida, arquivo acima do tamanho ou que não é um executável do Windows mostram **Atualização recusada por segurança**, sem **Tentar de novo** e sem link de download direto: a ação é **Consultar página oficial da versão**.

Antes de fechar, o app confere se há projetos **Rodando** ou **Iniciando**. Se houver, **Atualizar agora** abre a pergunta "Há projetos em execução.", com a lista dos projetos e as opções **Agora não** (foco inicial; Escape tem o mesmo efeito) e **Atualizar e encerrar processos**. **Agora não** não baixa nada. A escolha vale para os processos listados: se outro projeto for iniciado durante o download, a pergunta volta antes de fechar, e **Agora não** descarta o arquivo preparado. Fechar o app encerra só os processos que ele gerencia; containers iniciados pelo Compose (`up --detach`) continuam rodando.

O aviso de nova versão e **Configurações > Atualizações** mostram uma linha com o que mudou. Ela vem das notas da própria release oficial, na mesma consulta que encontrou a versão: é a frase em negrito que abre o primeiro parágrafo depois do título (por exemplo, `**Mais seguro para abrir projetos de terceiros e para atualizar.**`). O app mostra só texto puro, com até 140 caracteres, como "O que há de novo: ...". Sem essa frase, com links ou marcação dentro dela, ou acima do limite (a frase nunca é cortada), a linha diz "Confira as novidades na página da versão.". **Ver novidades** abre a página oficial da versão.

Esse fluxo funciona no `LocalCodePilot.exe` oficial quando a pasta permite escrita. No Windows, quando o executável não se chama `LocalCodePilot.exe` (por exemplo, o `.exe` avulso da release aberto direto da pasta Downloads), **Baixar atualização** abre o instalador oficial da versão (`LocalCodePilotSetup-<versão>-windows-x64.exe`); só uma release sem instalador cai no zip. No macOS, **Baixar atualização** abre o DMG universal correspondente; a troca do aplicativo permanece manual. Builds de desenvolvimento, Linux e pastas protegidas abrem a página oficial da release como alternativa. Quem usa a alpha 4 ou uma versão anterior no Windows precisa instalar a alpha 5 manualmente; a partir dela, as próximas versões poderão ser aplicadas pelo aplicativo.

**Novidades depois de atualizar.** Na primeira abertura de uma versão mais nova que `ultima_versao_vista` (em `workspace-state.json`), ou de um estado salvo pela Alpha 10 ou anterior, sem esse campo, o app mostra **LocalCodePilot atualizado para {versão}** uma vez. Fechar grava a versão. Numa instalação nova (sem estado salvo), na mesma versão ou numa versão mais antiga (uma atualização que falhou e voltou à anterior), o modal não aparece. As novidades vêm de `desktop/NOVIDADES.md`, embutido no executável: de 1 a 3 frases em texto simples por versão. Um teste falha no CI se a versão do app não tiver a sua seção válida, por isso toda mudança de versão acrescenta a seção dela.

### Estatísticas de uso (telemetria opcional, em preparação)

Fases 1 e 2 da telemetria opcional (T043 e T044). **Nas versões publicadas, ela não existe para quem usa o app:** o executável não tem destino de coleta, a opção não aparece em Configurações, nenhum evento é criado e nada é enviado. A opção só aparece num build feito com `LOCALCODEPILOT_TELEMETRY_ENDPOINT` (por exemplo, um receptor local de testes), e começa **desativada**; nunca é ligada sozinha, nem depois de uma atualização.

- **Consentimento:** Configurações > Privacidade > **Compartilhar estatísticas de uso**. A escolha fica em `telemetria.json`, na pasta de configurações, gravada pela gravação segura. Sem o arquivo, está desativada.
- **Identificação:** ao ativar, o app cria um UUID versão 4 com o gerador aleatório do sistema (`ring`), nunca derivado de hardware, nome do computador ou do usuário, e um segredo aleatório de 32 bytes guardado no cofre do app (Gerenciador de Credenciais no Windows). O segredo nunca sai do computador, exceto para provar um pedido de exclusão: cada lote leva só o SHA-256 dele (`installation_key`), que o serviço registra no primeiro lote. Sem o segredo, conhecer o UUID não basta para enviar eventos em nome da instalação nem para apagar os dados dela. O UUID é um identificador pseudônimo de instalação, não de pessoa. **Redefinir identificador** cria outro UUID e outro segredo.
- **Lote (contrato v1):** `{ "schema_version": 1, "installation_key": "<64 hex>", "events": [...] }`. O app confere o lote contra o contrato antes de enviar (`validate_batch`), com as mesmas regras do serviço; um lote fora do contrato é descartado.
- **Eventos (contrato v1):** `app_started`, `app_updated` (a versão mudou desde o último relatório), `update_failed` (só a categoria: `no_connection`, `invalid_response`, `download`, `verification`, `local`, `installer`), `project_started` (`result`: `success` ou `failure`) e `project_stopped`. Campos: `schema_version`, `event_id` (UUID, para deduplicação), `installation_id`, `event`, `app_version`, `os` (`windows`, `macos`, `linux`), `timestamp` (segundos Unix, pelo relógio do computador) e, quando se aplica, `result` ou `category`. Não há texto livre: nenhum nome de projeto, caminho, comando, log, mensagem de erro, variável de ambiente, credencial, nome do computador ou do usuário.
- **Envio:** fila só em memória (no máximo 100 eventos; os mais antigos saem primeiro), lotes de até 50 eventos e 16 KB, o primeiro 30 s depois da abertura e depois no máximo um a cada 5 minutos, numa thread curta, com timeout de 5 s. Até 3 tentativas com espera crescente; depois o lote é descartado. Nada é gravado em disco e nada bloqueia a interface nem o encerramento (a fila é descartada ao fechar).
- **Desativar:** para a coleta na hora, descarta a fila e ignora a resposta de um envio que já estava a caminho. A exclusão dos dados já recebidos é a ação separada abaixo.
- **Excluir dados enviados:** em Ver dados coletados, com confirmação. A coleta é desativada na hora; depois que o lote que estiver a caminho terminar (para nada chegar ao serviço depois da exclusão), o app envia `{installation_id, secret}` ao endereço de exclusão do serviço. Só a resposta 2xx conta como exclusão confirmada: o app avisa "Dados desta instalação excluídos do serviço." e esquece o identificador e o segredo (uma ativação futura cria uma instalação nova, sem ligação com a anterior). Qualquer outra resposta, timeout ou falta de conexão mantém o identificador para tentar de novo e mostra que os dados podem continuar no serviço. A exclusão é idempotente: uma instalação que nunca enviou um lote, ou que já foi excluída, também é confirmada. **Redefinir identificador** não apaga os dados enviados com o anterior.
- **Desempenho medido (2026-12-10, build de depuração, Windows 11, instância isolada):** memória de 123,1 MB sem destino e 123,6 MB com destino, opção ativada e um envio feito; abertura sem diferença perceptível. Estimativa: até ~30 KB de memória com a fila cheia e uma requisição de até 16 KB a cada 5 minutos.
- **Serviço de coleta (fase 2):** privado, fora deste repositório. Valida o mesmo contrato, limita tamanho e frequência por instalação, deduplica por `event_id`, grava o horário de recebimento, não guarda IP nem corpo bruto e apaga eventos com mais de 90 dias.
- **Pendências:** publicação do serviço e fase 3 (painel privado do mantenedor; T045). Só depois delas a opção aparece nas versões publicadas, com a política de privacidade.

### Preparação assistida do ambiente (experimental)

- O diagnóstico separa runtime ausente, versão incompatível, gerenciador de pacotes ausente, dependências do projeto e extensões PHP requeridas.
- Antes de executar uma instalação, a interface apresenta um plano com comando, origem do pacote, versão pretendida, necessidade de administrador e possíveis alterações no `PATH`.
- A execução só começa depois da confirmação do usuário e mantém logs e resultado para consulta.
- No Windows, existem provedores iniciais para instalar Node.js, Python, PHP e Java com `winget`. Os provedores de Go e Dart ainda não foram validados de ponta a ponta.
- O fluxo de PHP pode preparar o Composer por meio do instalador oficial verificado e diagnosticar extensões requeridas pelo projeto.
- O fluxo de Python pode criar um ambiente virtual local antes de instalar as dependências.
- npm, pnpm, Yarn, Bun, Composer e ferramentas de dependência Python são escolhidos de acordo com manifests, lockfiles e disponibilidade local.
- A compatibilidade de versão segue a restrição declarada pelo projeto; uma versão numericamente maior não é aceita automaticamente quando o intervalo não permite isso.
- Por exemplo, Python 3.13.5 é anterior ao requisito 3.14. Já PHP 8.5 só atende a um projeto PHP 8.4 quando a restrição do projeto também aceita a série 8.5.
- Depois da instalação, o ambiente é verificado novamente em vez de ser considerado pronto apenas porque o comando terminou.

### Experimental e em testes

- Inicialização e interrupção do ambiente completo de cada projeto com um clique.
- Verificação de runtimes e dependências antes de iniciar um ambiente.
- Instalação das dependências ausentes com um clique, usando o gerenciador detectado.
- Logs em tempo real da instalação, com diagnóstico e sugestão de correção quando ela falha.
- Migração assistida de versões legadas do Laravel como fluxo de recuperação, com simulação isolada, confirmação e backup dos manifests.
- Seleção automática entre npm, pnpm, Yarn e Bun por manifesto ou lockfile.
- Ação para abrir a aplicação quando uma URL local é identificada nos logs.
- Projetos e serviços ativos priorizados na tela de processos, com visualizador de logs em formato de terminal.
- Reinício de processos, limpeza da saída e abertura de URLs locais identificadas nos logs.
- Detecção da porta esperada e seleção automática da próxima porta livre para Laravel, Django, PHP e servidores Node.js compatíveis.
- Exibição da porta ajustada na interface e nos logs do processo; comandos que não permitem uma troca segura continuam bloqueados.
- Confirmação de que a porta ficou disponível antes de marcar o serviço como executando.
- Monitoramento da porta durante a execução, com timeout, detecção de queda e sugestões baseadas nos logs.
- Persistência local de favoritos, projetos recentes, portas, URLs, resultados e dos 200 logs mais recentes por serviço.
- Ação **Retomar ambiente** após reabrir o aplicativo, sem reiniciar processos automaticamente.
- Verificação diária de novas releases, com suporte ao canal alpha e acesso ao download oficial.
- Identificação do processo conflitante no Windows, com confirmação antes de encerrá-lo.
- Detecção de comandos do Cargo, npm, Composer, PHP, Laravel, Lumen, Django, Python e Java, além do reconhecimento inicial de Go, Dart e Flutter.
- Inicialização e interrupção manual de processos pela interface.
- Exibição de estado, PID e saída básica dos processos.
- Execução de comandos na pasta correta de módulos em monorepos.
- Encerramento dos processos gerenciados ao fechar o aplicativo.

O gerenciamento de processos ainda está em fase inicial. Antes de usá-lo em projetos importantes, confira o comando e a pasta de execução apresentados na interface. O tratamento de árvores de processos fora do Windows ainda não está finalizado.

Nos cartões de projeto e na tela **Processos**, o LocalCodePilot identifica comandos a partir dos arquivos do projeto e mostra se o ambiente está pronto, sem runtime ou sem dependências. Nos ecossistemas já integrados, **Instalar dependências** executa em segundo plano o gerenciador detectado. Antes da confirmação, o usuário pode conferir o comando, a origem do pacote, a versão, a necessidade de administrador e possíveis mudanças no `PATH`. **Iniciar ambiente** sobe os serviços classificados como executáveis, e **Abrir aplicação** só deve ser oferecido quando existir uma URL local válida. Como esta área ainda é experimental, confira sempre o comando e a pasta de execução mostrados na interface.

Serviços com uma URL HTTP local são verificados em segundo plano a cada dez segundos, com limite de três segundos por consulta. Em **O que roda**, na página do projeto, cada processo mostra o código HTTP e o tempo de resposta; respostas `2xx` e `3xx` aparecem como saudáveis, respostas `4xx` e `5xx` pedem atenção e falhas de conexão aparecem como **HTTP sem resposta**. Redirecionamentos não são seguidos e uma falha HTTP não encerra o processo: a disponibilidade da porta continua sendo usada para controlar o ciclo de vida do serviço. Uma URL anunciada nos logs não torna o serviço disponível antes de a porta estar aberta. No Windows, executáveis nativos são iniciados diretamente; ao parar um serviço gerenciado, o aplicativo também encerra seus processos filhos.

### Limitações conhecidas

- No Windows sem o suporte a caminhos longos (o padrão), nenhum programa inicia numa pasta cujo caminho passa de 260 caracteres, nem pelo terminal. O app diz isso e sugere mover o projeto para um caminho mais curto, como `C:\projetos`.
- A associação automática entre frontend, API, worker e outros microsserviços de um mesmo produto ainda não foi implementada.
- A abertura automática no navegador depende de uma URL confirmada e ainda precisa de mais testes de regressão.
- A classificação de PHP, JavaScript e sites estáticos está sendo ampliada com casos reais; projetos ambíguos devem ter o comando conferido antes da execução.
- Instalação de runtime, alterações no `PATH` e comandos que exigem administrador dependem de confirmação explícita do usuário.

### Em desenvolvimento

A versão `1.0.0-rc.3` tem suporte principal no Windows. Em 2026-12-24, no Windows 11, os fluxos de Laravel/PHP (com SQLite, MySQL, MariaDB e PostgreSQL), Node, Python, Rust, Docker Compose e comandos personalizados foram executados de ponta a ponta pela interface no código desta versão, com o registro de teste preservado nos três bancos ao fechar e reabrir o app; a proteção contra conflito de nomes do Compose passou no teste real com o Docker; a atualização pelo app da 1.0.0-rc.1 para a 1.0.0-rc.2 concluiu com os projetos preservados. Antes, em 2026-12-22 e 2026-12-23, o Podman (inclusive ligar o motor com confirmação) e a atualização da 1.0.0-alpha.2 com favoritos, comandos e banco preservados foram validados na 1.0.0-beta.1. O DMG universal do macOS passa pela validação automatizada no CI e não foi testado num Mac real pela equipe. O Linux é coberto pelos testes automatizados no CI e não tem pacote.

- Detecção de frameworks e metadados mais detalhados.
- Suporte de execução e abertura de ponta a ponta para Go, Dart e Flutter.
- Mais fixtures e testes de regressão para a classificação de PHP, JavaScript e sites estáticos.
- Diagnóstico mais preciso das conexões com PostgreSQL, MySQL, MariaDB e SQL Server, com orientação para configuração pelo usuário.
- Aperfeiçoamento do histórico de instalações e migrações assistidas.
- Assinatura digital e instalador seguro para reforçar a atualização integrada.
- Monitoramento contínuo de alterações no filesystem.
- Assistente para criar novos projetos.
- Melhorias de acessibilidade e experiência de uso.
- Validação manual do DMG universal, da instalação e da primeira abertura em Macs Intel e Apple Silicon.

### Regra de documentação

Toda correção, alteração de comportamento ou funcionalidade incluída no LocalCodePilot deve atualizar este README no mesmo commit, mantendo o estado atual do produto claro para quem baixa ou contribui com o projeto. O histórico detalhado de cada versão também deve ser registrado no [CHANGELOG.md](../CHANGELOG.md); documentações técnicas mais extensas podem ficar em `docs/`, sempre com um link neste README.

A documentação pública deve se limitar ao uso, desenvolvimento e contribuição no produto. Procedimentos administrativos, credenciais e configurações privadas do mantenedor permanecem somente em arquivos locais ignorados pelo Git.

### Arquitetura

```text
LocalCodePilot
├── core/       # domínio: projetos, runtimes, processos, portas e ambientes
├── platform/   # filesystem e integrações específicas do sistema operacional
├── runtime/    # detecção de runtimes e tecnologias
├── services/   # modelos e futuras integrações com serviços locais
├── cli/        # interface de linha de comando
└── desktop/    # interface gráfica nativa
```

O fluxo de dependências mantém o domínio independente:

```text
Desktop ─┐
CLI ─────┼──> Core
Daemon ──┤      ↑
Cloud ───┘      ├── Runtime
                ├── Platform
                └── Services
```

O `core` não depende de interface gráfica nem de APIs específicas do sistema operacional. `platform`, `runtime` e `services` implementam capacidades consumidas pelas interfaces externas.

### Pré-requisitos

- Rust e Cargo instalados por meio do [rustup](https://rustup.rs/).
- Toolchain compatível com Rust 2024.
- Dependências nativas exigidas pelo `eframe` na plataforma utilizada.

Confira a instalação:

```powershell
rustc --version
cargo --version
```

### Executar o desktop

Na raiz do repositório:

```powershell
cargo run
```

O desktop é o membro padrão do workspace. A forma explícita equivalente é:

```powershell
cargo run -p localcodepilot-desktop
```

### Usar a CLI

Mostrar informações do ambiente:

```powershell
cargo run -p localcodepilot-cli -- status
```

Procurar projetos automaticamente:

```powershell
cargo run -p localcodepilot-cli -- scan
```

Inspecionar um diretório específico:

```powershell
cargo run -p localcodepilot-cli -- inspect .
```

### Desenvolvimento e qualidade

```powershell
cargo fmt --check
cargo check --workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

Para verificar alterações automaticamente sem reiniciar a janela desktop:

```powershell
cargo watch -x "check -p localcodepilot-desktop"
```

#### Testar a atualização entre duas versões (Windows)

```powershell
.\scripts\e2e-update-windows.ps1                      # todos os cenários
.\scripts\e2e-update-windows.ps1 -Cenario sucesso,rollback -Recompilar
```

O script compila o mesmo commit como `0.4.0-alpha.90` e `0.4.0-alpha.91`, com a feature `update-test-feed`, e serve uma release falsa por um servidor local (`desktop/examples/update_test_feed.rs`, só em `127.0.0.1`). Depois, ele clica em **Atualizar agora** pela UI Automation e confere sozinho o executável final, as sobras, o registro e o texto na tela. Os cenários são:

- `sucesso`;
- `sha-errado`;
- `queda-no-meio` (o servidor cai durante o download);
- `rollback` (a nova versão fecha ao iniciar);
- `confirmacao-lenta` (a nova versão demora mais que a espera do auxiliar; o teste fecha a janela do atualizador no meio e confere que a atualização continua);
- `fechamento-lento` (o app demora a fechar, e a janela do atualizador diz que está aguardando);
- `sem-conexao`;
- `assinatura-invalida` (checksums assinados com outra chave).

Tudo roda numa pasta descartável (`-Pasta`, por padrão `%TEMP%\lcp-e2e-update`), com `APPDATA`, `LOCALAPPDATA`, `TEMP` e instalação próprios. O script só encerra processos que rodam dessa pasta.

A feature `update-test-feed` vem desligada. Com ela, a variável `LOCALCODEPILOT_TEST_FEED` aceita só `http://127.0.0.1:<porta>` ou `http://localhost:<porta>`. Ela **nunca vai para uma release**, por três motivos:

- um build `--release` com a feature não compila;
- o workflow de release confere que os executáveis publicados não contêm o feed;
- sem a feature, a variável é ignorada.

### Build de produção

```powershell
cargo build --release --workspace
```

No Windows, os executáveis são gerados em `target\release\`.

No macOS, o workflow de validação compila um binário universal, confirma com `lipo` a presença das arquiteturas Intel e Apple Silicon e executa `scripts/package-macos.sh` para criar e verificar o DMG. Esse artefato é somente para validação até a conclusão do teste num Mac real.

### Contribuição

O projeto ainda está definindo suas APIs e seus fluxos principais. Antes de implementar uma funcionalidade grande, abra uma issue ou descreva claramente a proposta para que ela possa ser alinhada à separação entre domínio, plataforma e interfaces.

Ao enviar alterações, execute a formatação, os testes e o Clippy apresentados acima.

---

## English

This document describes version `1.0.0-rc.3`.

**Windows:** the `1.0.0-rc.3` packages for Windows 10/11 x64 are the installer (`LocalCodePilotSetup-1.0.0-rc.3-windows-x64.exe`) and the portable ZIP, which go on the [releases page](https://github.com/cjulio1993/LocalCodePilot/releases) when the version is published. Before opening a file, compare its SHA-256 with the `SHA256SUMS.txt` of the same release; the files are not digitally signed yet. Alpha 8 and Alpha 9 users can use **Update now**; if the update does not complete, install with the installer or the ZIP. On an Alpha 9 installed with the installer, **Update now** replaces only the executable, and the Windows program list keeps showing 0.4.0-alpha.9; starting with Alpha 10, the update runs the official installer. Alpha 7 users should install with the installer or the ZIP.

**Experimental macOS package:** Alpha 10 includes a universal DMG for Intel and Apple Silicon intended for testing on real Macs. The application uses an ad hoc signature and is not notarized. See [docs/README-MACOS.txt](README-MACOS.txt).

### What is LocalCodePilot?

LocalCodePilot aims to bring the machine's development projects, runtimes, processes, ports, and services together in one place. Instead of requiring every project to be registered manually, the application automatically searches for projects and identifies their technologies from the files found in each directory.

The project provides two interfaces powered by the same core:

- A native desktop application built with `egui` and `eframe`.
- A CLI for discovery, inspection, and terminal automation.

The user interface is not the whole product. Domain rules live in an independent core that may later power the desktop, CLI, a daemon, or remote integrations.

### How it works

When the application starts, LocalCodePilot:

1. Resolves common project locations on the machine.
2. Scans those directories in the background.
3. Skips dependency, build, archive-metadata, and virtual-environment directories.
4. Recognizes Git repository roots, manifest-based projects, and local folders containing source files.
5. Detects available runtimes and commands and builds a catalog shared by the desktop and CLI.

Directories such as `.git`, `node_modules`, `target`, `vendor`, `dist`, `build`, `.venv`, and `venv` are not scanned. Search depth is also limited to prevent unnecessarily broad filesystem scans.

### What already works

- Native Rust desktop application.
- Dashboard populated through automatic project discovery.
- Directory scanning outside the UI thread.
- Detection for Rust, Node.js, PHP, Python, and Java.
- Experimental recognition of Go, Dart, Flutter, and static sites.
- Local-project detection without Git or manifests based on source-file extensions.
- Repository-root identification and initial monorepo support.
- Project catalog search.
- Duplicate-path prevention.
- Configurable, removable, and persistent project discovery locations.
- Three most recently modified projects on the overview page.
- Opening project folders in Visual Studio Code.
- Basic system and memory information.
- Computer-user initials generated automatically in the interface.
- Project cards that adapt to the available window space.
- CLI commands for `status`, `scan`, `inspect`, `containers`, and `databases`.
- Phosphor icons in the desktop interface.
- Built-in help page with a quick-start tutorial and troubleshooting guidance.
- Modular Cargo workspace architecture.

### Using the desktop app

1. **Projetos** (projects) is the start page. Review the search folders, add more if needed, and use **Atualizar** (refresh) to discover projects again. The search finds a project by name or folder and also by service, port, or container.
2. Each row shows the type, the state (Rodando, Parado, Iniciando, or Com problema), the reason, the address, and the action for now: **Parar** (stop) while it runs; otherwise prepare the environment, install dependencies, or **Iniciar** (start). When something fails to start, the row shows why; **Detalhes** opens the project's page.
   - **Waiting for the port:** a server that spends 30 seconds without opening its port and without writing to the log becomes **Com problema**. Each new log line renews those 30 seconds. Commands that compile before running (`go run`, `cargo run`, `dotnet run` and `watch`, Maven, Gradle, sbt, `swift run`, Mix, Cabal, Stack, `zig build`, `flutter run`, `dart run`, Leiningen, Clojure, Julia, and `java File.java`) may wait silently. The ceiling, for all, is 10 minutes from the click on **Iniciar**. After 30 seconds, the reason reads "Preparando o projeto. A primeira execução pode levar alguns minutos." Another program on the reserved port is still reported after 30 seconds.
   - **Folders with projects running:** **Adicionar pasta** (add folder), **Atualizar** (refresh), and removing or restoring folders work while projects run. The new search keeps the state, PID, and port of the active processes (running, starting, or compiling). An active project the search no longer finds, because its folder left the search, stays in the list with "Fora das pastas de busca" (outside the searched folders) until it stops, and leaves at a later search.
   - **Starting one process:** in **O que roda** (what runs), the **Iniciar** (start) and **Reiniciar** (restart) of one process, in a project with a database, go through the same steps as the project's **Iniciar**: the database login test (preparing or starting the managed server) and the confirmation of pending migrations. Then only that process starts. In projects without a database, the process starts right away.
   - **Closing the app:** the processes LocalCodePilot started stop when it closes. With any running or starting, closing the window opens "Fechar o LocalCodePilot?" (close LocalCodePilot?), naming the projects, with **Cancelar** (cancel) and **Parar projetos e fechar** (stop projects and close). If a Compose service of a listed project was running at the last check, the dialog adds "Os containers do Compose continuarão rodando." (the Compose containers keep running): closing the app does not stop containers. The restart of an update does not ask again, because the update's confirmation already lists the projects.
3. On the project's page, **O que roda** (what runs) shows each process and each container of the project, with state, port, **Ver logs**, **Detalhes**, and the actions; **Banco de dados**, **Logs**, and **Detalhes técnicos** complete the page.
4. For a project with containers, **O que roda** shows each Compose environment with its services and the state of each one. **Start**, **Stop**, and **View logs** sit on the environment; **Other actions** validates Compose, queries status, and controls each container; **Technical details** shows image, ports, ID, and the exact command. Containers that do not belong to a listed project appear in **Ambiente** (environment), under **Encontrado neste computador** (found on this computer), with only **Ver logs**.
5. **Ambientes de projetos** (project environments), at the top of Projects, gather projects already found under a name and an order. **Iniciar** (start) triggers each project's own **Iniciar** (with the usual confirmations, database, migrations, and Compose conflict protection), one at a time. The next one starts only once the current one is running: its site answered, or it is Running with its port open for 5 seconds, or, without a port, with its process alive for 5 seconds ("Processo em execução; prontidão do serviço não verificada.", process running; service readiness not verified). A project in Com problema, or one that goes back to Parado with no confirmation open (start cancelled or process that ended without an error), stops the sequence; the ceiling is 15 minutes per project. A project that was already running stays out of what **Parar** stops. **Parar** (stop) stops, in reverse order, only the projects that run of the environment took from stopped to running; Compose projects go through the usual container confirmation, one at a time. That memory lasts while the app is open: after reopening, the environment offers no **Parar** until a new **Iniciar**. Environments are kept in the app state (`ambientes_de_projetos`, with the name and the project paths).
6. **Open application** appears when a candidate local URL exists. **Application responding** requires a healthy HTTP result; **services active** or **containers active** does not mean the site works.

The app locally stores scan folders, favorites, recent projects, service history, and recent logs (up to 200 lines per service and 40 preparations with up to 500 lines). Saved logs older than 30 days are deleted when the app opens, and **Limpar histórico** (Clear history), in Settings, deletes them all. Before saving, and also in the containers' **Copiar logs** (Copy logs), values in `NAME=value` or `NAME: value` with `PASSWORD`, `PASSWD`, `TOKEN`, `SECRET` or `KEY` in the name, in `Bearer value` and in `scheme://user:password@` become `••••`. The live output in **View logs** is not masked, and formats outside this list are not recognized. The configuration copy taken before an update leaves the logs out. It does not automatically restart processes on launch. It checks for updates periodically; on Windows, a compatible package can be downloaded and applied after the checksums signature and the SHA-256 are verified.

### Current support matrix

Recognizing a project does not mean that its preparation, execution, and browser-opening workflow is complete. This matrix describes the actual alpha status:

| Ecosystem | Recognized in the project | Checked on this computer | Assisted Windows setup | Starts | Opens in the browser |
| --- | --- | --- | --- | --- | --- |
| Rust / Cargo | Yes | Yes | No | Yes | Yes, when the program is a web server |
| Node.js / JavaScript | Yes | Yes | Experimental | Yes | Yes |
| PHP (`php -S`) | Yes | Yes | Experimental | Yes | Yes |
| Laravel | Yes | Yes | Experimental | Yes, preparing `.env`, the key, and SQLite tables in a freshly cloned project | Yes |
| Lumen | Yes | Yes | Experimental | Yes, preparing `.env` in a freshly cloned project | Yes |
| PHP with Compose | Yes | User-provided Docker/Podman | Does not install the engine | Start services in Containers | Likely address, in Containers |
| Python (`app.py`, `main.py`) / Flask | Yes | Yes | Experimental | Yes | Yes |
| Django | Yes | Yes | Experimental | Yes | Yes |
| Java / Spring Boot with the Maven wrapper | Yes | Yes | Experimental | Yes | Yes |
| Java / Spring Boot with the Gradle wrapper | Yes | Yes | Experimental | Yes | Yes |
| Go (`go run .` or `go run ./cmd/<name>`) | Yes | Yes | Initial implementation, not validated | Yes | Yes, when the program is a web server |
| Dart (`bin/main.dart`, `bin/server.dart`, `bin/<package>.dart`) | Yes | Yes | Initial implementation, not validated | Yes | Yes, when the program is a web server |
| Flutter | Yes | Yes | No | Yes: web (`web-server`, port 4180) and Windows | Flutter web yes; the desktop app opens its own window |
| .NET (C#, F#) | Yes | Yes | No | Yes (`dotnet run --project`) | Yes, on the `launchSettings.json` port |
| Ruby (Rails, Rack, Sinatra) | Yes | Yes | Yes: **Prepare environment** installs Ruby with winget; `bundle install` into the project's `vendor/bundle` | Yes (`bin/rails server`, `rackup`, `ruby app.rb`) | Yes |
| Deno | Yes | Yes | Yes: **Prepare environment** installs Deno with winget | Yes (`deno task dev` or `deno run main.ts`) | Yes |
| Kotlin (Gradle: Ktor, Spring Boot, `application`) | Yes | Yes | No; Gradle downloads the compiler | Yes (`gradlew run` or `bootRun`) | Yes |
| Kotlin without Gradle (`main.kt`) | Yes | Yes | No: the card says to install Kotlin (there is no winget package) | Yes: `kotlinc main.kt <other .kt files in the folder> -include-runtime -d <folder outside the project>/main.jar`, then `java -jar` | Yes, when the program is a web server |
| Elixir (Phoenix, Mix) | Yes | Yes | Yes: **Prepare environment** installs Erlang and Elixir with winget; `mix deps.get`, with Hex and Rebar when missing | Yes (`mix phx.server` or `mix run --no-halt`) | Yes |
| Swift (Swift Package Manager, Vapor) | Yes | Yes | Yes: **Prepare environment** installs Swift with winget; on Windows it needs Visual Studio Build Tools with C++ | Yes (`swift run`, with the Visual Studio environment set up by the app) | Yes, when the package is a server |
| Scala (sbt, Play) | Yes | Yes | Yes: **Prepare environment** installs sbt with winget, and sbt downloads the dependencies | Yes (`sbt --server run`, or `sbt run` on sbt 1.x) | Yes |
| Clojure (`deps.edn`) | Yes | Yes | Yes: **Prepare environment** installs Babashka with winget (and Java 17+, if missing) | Yes (`bb clojure -M:run`) | Yes |
| Haskell (Stack) | Yes | Yes | Yes: **Prepare environment** installs Stack with winget; **Install dependencies** downloads GHC and builds | Yes (`stack run`) | Yes, when the program is a web server |
| Zig | Yes | Yes | Yes: **Prepare environment** installs Zig with winget | Yes (`zig build run`) | Yes, when the program is a web server |
| Perl, Lua, R, Julia | Yes | Yes | Yes: **Prepare environment** installs the language with winget (Perl: Strawberry Perl; without it, the app uses Git for Windows' Perl) | Yes, through the entry file (`main.pl`, `main.lua`, `main.R`/`app.R`, `main.jl`… or the only file of that language in the folder); a Shiny `app.R` opens as a site (port 3838) | Yes, when the program is a web server |
| Prolog (SWI-Prolog) | Yes, from the content of `main.pl` (`:-` means Prolog; `use strict`, `my $`, `sub` mean Perl; when unclear, the card asks for the choice, which is saved in the project and can be changed in Detalhes técnicos) | Yes | Yes: **Prepare environment** installs SWI-Prolog with winget | Yes, `swipl main.pl` with `:- initialization(...)` or `swipl -g main -t halt main.pl` with a `main` predicate | No |
| Racket, Common Lisp (SBCL), OCaml, Erlang, Groovy | Yes | Yes | Yes: **Prepare environment** installs SBCL, Erlang/OTP, and Groovy (with Java 21) with winget, and OCaml through MSYS2; not Racket yet (its winget package does not match the installer) | Yes, through the entry file (`racket main.rkt`, `sbcl --script main.lisp`, `ocaml main.ml`, `escript main.erl`, `groovy main.groovy`) | Yes, when the program is a web server |
| D (DMD), Nim, Ada (GNAT) | Yes | Yes | Yes: **Prepare environment** installs DMD with winget, and Nim (with GCC) and GNAT through MSYS2 | Yes, through the entry file (`main.d` or `app.d`, `main.nim`, `main.adb`): builds in a folder outside the project and runs | Yes, when the program is a web server |
| COBOL, Fortran, Pascal, Assembly (NASM) | Yes | Yes | Yes: **Prepare environment** installs GnuCOBOL, gfortran, and NASM with GCC through MSYS2 (winget's `MSYS2.MSYS2` and `pacman`), and Free Pascal with winget | Yes, through the entry file (`main.cob`, `main.f90`, `main.pas`, `main.asm`… or the only file of that language in the folder): builds in a folder outside the project and runs | Yes, when the program is a web server |
| Cabal-only Haskell, Clojure with Leiningen | Yes | Yes | No | Yes (`cabal run` with one executable in the `.cabal`; `lein run` with `:main`) | Yes, when the program is a web server |
| C/C++ with CMake or Meson | Yes | Yes (CMake or Meson; not the compiler) | Yes: **Preparar ambiente** installs CMake or Meson with winget | Yes, with a single executable: configures, builds, and runs | Yes, when the program is a web server |
| C/C++ without CMake or Meson, and any other language | Yes, those listed | Yes, those listed | No | With the command you define | Yes, when the program is a web server |
| Static site / frameworkless JavaScript | Yes | Requires an available local server | No | Yes | Yes |
| Containers / Docker / Podman | Yes | Yes; does not install the engine | No | Yes, with Docker or Podman (choose under "Start with") | Yes, through the published address, in Containers |

"Yes" under **Starts** and **Opens in the browser** means validated end to end on Windows 11 with a reference project: install dependencies, start, find the port of the process itself, get a response from the site, stop, restart, and report when another program holds the port. On macOS and Linux, automated tests run on every change; end-to-end validation on macOS happens before Alpha 8 is published.

"Recognized in the project" uses manifests and source files; a language the app does not start yet needs a manifest or two source files in the same folder. One conventional entry file alone is also enough: `main.py`, `app.py`, `main.rb`, `app.rb`, `Main.java`, `main.pl`, `app.pl`, `script.pl`, `main.lua`, `main.R`, `app.R`, `main.jl`, `app.jl`, and `run.jl`. The folder becomes a project and the search goes on in its subfolders; there, loose files (such as `tests/` with two `.py` files) do not make a project, but a manifest, `.git`, or another entry does. Node, Go, and Rust are left out: their projects have `package.json`, `go.mod`, or `Cargo.toml`. A language is also recognized from a Compose service image or a Dockerfile `FROM` (for example, `python:3.12-slim`), and the card says where it came from: "in the project files" or "in the image of service api". Databases, web servers, and other non-language images do not count.

"Checked on this computer" is the **Languages on this computer** section in Settings: the app looks for each language's program in `PATH` and in default install folders, asks for its version with a 10-second limit, and shows "Installed · version", "Installed · version unavailable", or "Not found in the checked locations"; the checked locations and the program path are under Technical details. The Microsoft Store `python.exe` shortcut without Python installed behind it counts as not found. Nothing is installed from this section.

**Projects without a framework.** When no manifest or framework says how to start, the app uses the simplest way the files allow, without asking anything: a Java file with `main` runs with `java Main.java`; a folder of PHP pages without `index.php` starts with PHP's built-in server and a home page that lists the files; HTML pages (at the root with any name, or an `index.html` in a subfolder) open as a static site with the file list. Projects with containers still start through them.

**Entry file.** In Perl, Lua, R, and Julia, with no framework or manifest giving the command, the app runs the entry file only when it is unequivocal: one of the usual names (`main`, `app`, `script`, or `run`, depending on the language) or the only file of that language in the folder. Cabal-only Haskell uses `cabal run` when the `.cabal` declares a single executable, and Clojure with Leiningen uses `lein run` when `project.clj` has `:main`. With more than one possible entry, the app does not pick: the card says there is more than one way to start the project and asks which command to use, and Technical details lists the possible entries. A script in a language the project does not have is never started. Technical details shows, for each detected command, its name (with the language), the effective command, and the working folder.

**Build before run (C/C++).** In a CMake (`CMakeLists.txt`) or Meson (`meson.build`) project that declares a single executable (`add_executable` or `executable`), **Iniciar** configures the project, builds that target, and runs the program. The build folder stays outside the project, in the app cache (`%LOCALAPPDATA%\LocalCodePilot\builds` on Windows, `~/Library/Caches/LocalCodePilot/builds` on macOS, `~/.cache/localcodepilot/builds` on Linux), and configuration runs only the first time. The commands are `cmake -S <project> -B <folder> -DCMAKE_RUNTIME_OUTPUT_DIRECTORY=<folder>/bin` and `cmake --build <folder> --target <target> --config Debug`, or `meson setup <folder> <project>` and `meson compile -C <folder>`. The confirmation and Technical details show the steps and the program; a different target asks again. While building, the card shows that the project is compiling, with **Ver logs** and **Parar** (which ends the build); the build output appears in the logs. If the build fails, the program does not run and the card says so, with **Ver logs** and **Tentar de novo**. With more than one executable, the app does not pick and Technical details lists the targets. If CMake or Meson is missing, **Preparar ambiente** installs it with winget (on Windows); the C/C++ compiler (Visual Studio Build Tools with C++, GCC, or Clang) is not installed by the app.

**Define start command.** When the app still finds no command, the card says what **Iniciar** looks for in that language, for example "Nada para iniciar. Procuramos um main.py, app.py ou manage.py." (nothing to start; the app looks for a main.py, app.py, or manage.py), and offers **Define start command**. Each hint matches an entry the detection accepts. For languages without a simple entry, the card says nothing to start was found and to define the start command if you already know how to run the project; the recognized languages stay in Detalhes técnicos. You enter a name, the program (in `PATH`, inside the project, or by full path), the arguments, the working folder inside the project, and optionally the port; the dialog shows exactly what will run. The command runs without a terminal: `&&`, `|`, `;`, redirections, and variables are refused with the advice to put the command in a project script. Once saved, it works like a detected command (start, stop, logs, port, and **Open site**), the card shows "Command you defined", and Technical details lets you edit, remove, or add another. Commands are stored in the app state and cannot be changed while they run.

The site address comes from what the server prints in its log (`http://localhost:3000`) or, when it prints nothing, from the port the process itself or a child process listens on, read from the system (the TCP table on Windows, `lsof` on macOS, `lsof` or `ss` on Linux). Servers such as Express, Spring Boot, or a custom Rust server therefore show **Open site** even without printing their address. If the server closes because its port is already in use, the card says "Another program is using the port" and the log names the program.

On Windows, paths longer than 260 characters make `pip` and the Maven wrapper fail while installing dependencies. Prefer short project folders or enable Windows long path support.

### Classification and execution

- Framework manifests and characteristic files take precedence over isolated file extensions.
- Git repositories containing Flutter alongside other projects retain independent runtimes in classification, including Dart, Node.js and Go.
- A PHP project containing HTML or public files remains a PHP project and should use a PHP server, not the static-site server.
- Gradle with `settings.gradle` and the build in a subproject (the `gradle init` layout, with `app/`): when the root runs nothing and only one subproject is an application (`application`, Ktor, or Spring Boot), Iniciar uses the root wrapper with `:app:run` (or `:app:bootRun`). With more than one application, the app asks for the command and lists the subprojects in technical details ("Gradle: app, admin"). Files with CRLF line endings and the Kotlin plugin from the version catalog (`alias(libs.plugins.kotlin.jvm)`) are recognized.
- `laravel/framework` identifies Laravel and uses `php artisan serve`; `laravel/lumen-framework` identifies Lumen and uses `php -S localhost:8000 -t public`, because Lumen does not provide `artisan serve`.
- A PHP site without `artisan` and without a root `index.php`, but with `public/index.php` (Slim, Mezzio or a custom front controller), uses `php -S localhost:8000 -t public`.
- A static site is created only from the root containing its entry document and when no higher-priority backend or framework is present.
- Internal directories such as `public`, `web`, `dist`, and `build` should not become independent projects when they belong to another application.
- Web services expose a URL after it is confirmed; terminal applications should remain observable through their logs.
- Static-site ports are derived from the project path to reduce conflicts and prevent another project's URL from being reused.
- PostgreSQL, MySQL, MariaDB, SQL Server and SQLite declared in `.env`/`.env.local` appear in diagnostics; local ports are checked without exposing credentials. See [docs/DATABASES.md](DATABASES.md).
- In PHP projects, a literal `DB_HOST` in `wp-config.php` identifies the MySQL destination. When the site has Compose (in the site folder, in a subfolder such as `docker/`, or declaring the site image elsewhere in the project), the app routes startup to Containers: a name such as `db` only resolves inside its network and is shown as a container database, not a remote server. A port check does not verify credentials or database existence.
- Related applications stored in separate repositories or directories show as separate projects. To start them together, create a **project environment**; the app does not build these environments on its own.

### Card diagnosis: rules and precedence

Each card's state, reason, and action come from the first rule that holds, in the order of the Portuguese table above (the rule names appear in Portuguese in the app). When two conditions hold at the same time, the earlier rule wins. In **Detalhes técnicos**, "Por que este diagnóstico?" shows the rule and what the app found. A fact the app did not check is shown as "não verificado" (not verified), never as a presumed cause.

### Export diagnosis

**Exportar diagnóstico** (export diagnosis), under a project's **Detalhes técnicos**, opens "Save as" and writes a JSON file for support only after you choose where. Cancel creates no file, and the app never sends the file anywhere. The fields and the masking are listed in the Portuguese section above (format `localcodepilot-diagnostico`, version 1). The file never carries logs, `.env` contents, manifests, configuration files, or Compose output. Personal and project folders, credentials in addresses, other servers' names, and known secret formats are masked, and a text that still looks sensitive is left out. Other formats may pass, so review the file before sharing it.

### Containers: controlled execution (under validation)

The **O que roda** section of each project's page discovers Dockerfiles, Containerfiles and Compose manifests and checks Docker/Podman and Compose availability in the background. It groups by project the declared services and the containers the engines report: a container joins a project only when the engine recorded the same folder and the same Compose project name; the rest appear under **Other containers**. Each service shows as Running, Restarting, Paused, Stopped, Problem (only when the exit code indicates a failure), or Not created yet. **Stop** uses the engine the environment is already running on. When the selected engine is ready, the app can validate the configuration, run `up --detach`, `stop`, query status with `ps --all` on Docker or `ps` on Podman, retrieve the latest 200 log lines, and build a standalone Dockerfile. Every action shows its command and working directory for confirmation, runs without an external console, keeps output in a scrollable area, and supports cancellation; each execution has a 30-minute limit.

On the card of a project with containers, **Stop** opens the same confirmation when each running environment uses a single engine and passes the checks: it lists what will stop and what will keep running. The app passes every profile to Compose, so `compose stop` reaches every service in the file; only containers no longer in the file keep running. With more than one environment running, a single confirmation, **Parar todos** (stop all), lists what stops in each environment, and they stop one after the other. Under **Outras ações** (more actions), each service whose image Compose builds has **Reconstruir** (rebuild): `compose up --detach --build` with the service and the others built the same way (same context, Dockerfile, build arguments and `target` stage, like the workers of an API in a single Dockerfile with `ARG SERVICE`). It asks for confirmation, which lists the services included, and passes the same protection as Iniciar. When that cannot be stated, the button says **Stop in Containers**. Containers refreshes every 15 seconds; on Overview, Projects, and Processes, only the container list is queried every 30 seconds to keep cards and counts current. Containers are matched to their project even when Compose lives in a subfolder or recorded the folder with different casing on Windows. For Podman, names, ports, and URLs are read from its own `podman ps` format. Web ports published by Compose or a container provide candidate browser URLs; a published port does not confirm an application response.

To keep one project from affecting another, the app identifies each Compose environment by engine, by the project name the Compose provider itself resolves, and by the folder its containers were created from. When two projects resolve the same name (such as two `docker/compose.yaml`), when containers with that name come from another folder, when volumes have no confirmed origin, or when this cannot be confirmed, start and stop are blocked, with an explanation and a suggested `name:` to copy. When the other project's containers are running, **Stop the other project's containers** stops them by the IDs listed in the confirmation, without removing volumes, after checking again that they are still the same. See [docs/CONTAINERS.md](CONTAINERS.md).

LocalCodePilot does not install Docker/Podman or start the engine VM. When an engine is not ready, its card shows **guided setup**: what is missing (WSL, installation, stopped engine, Podman machine, Compose provider), official commands with a **Copy** button for the user to run in a terminal, links to the official documentation, and Docker Desktop licensing terms. While an engine is missing, **Check engines and files** re-reads the system `PATH`, so no app restart is required. Confirmed `up` and `build` actions may download or build images. Recognized Compose override files are passed to the provider in the displayed order; the local preview still does not resolve variables, profiles, `include`, `extends`, or external references, so effective validation is delegated to Compose. A standalone Dockerfile only offers image building because the app does not invent an image name, ports, or a run command. CI automatically verifies the Docker and Podman command flows with a minimal project. On Windows 11, Docker Desktop passed UI validation for `config`, `up`, `ps`, logs, `stop`, build, and cancellation; Podman passed `config`, `up`, `ps`, logs, and `stop`, while its build passed through the CLI. For compatibility with earlier `podman-compose` versions, Podman uses `config` without `--quiet` and `ps` without `--all`. See [docs/CONTAINERS.md](CONTAINERS.md) and the diagnostic `containers <directory>` CLI command.

### In-app updates

Alpha `0.4.0-alpha.5.1` fixes update notifications: each operating system only receives releases with a compatible package. Incompatible cached notifications are discarded. Alpha 5 users should install this package manually if a macOS-only release notification prevents the in-app update.

When a newer release provides the update executable and `SHA256SUMS.txt`, **Update now** first checks the Ed25519 signature of `SHA256SUMS.txt` (`SHA256SUMS.txt.sig`) against the public key embedded in the app, then downloads the file in the background, verifies its SHA-256, closes LocalCodePilot, replaces only the executable, and opens the new version. A temporary helper copied from the app replaces the file that was in use; the helper and downloaded files are removed after startup is confirmed.

How the swap is protected:

- The helper waits for the LocalCodePilot that started it to finish closing. If the app does not close within 90 seconds, nothing is replaced.
- Before the swap, the configuration files are copied to `backups\antes-de-<version>` in the configuration folder. Only the latest copy is kept.
- The new executable is copied and verified in the app folder before two renames, so the folder is never left without `LocalCodePilot.exe` during the copy. The previous executable stays as `LocalCodePilot.update-backup.exe` until the new version confirms it opened.
- A journal (`update-state.json`, in the configuration folder) follows the update. If it is interrupted (for example, the computer shut down), the next startup finishes or undoes what was left and says which version is in use.
- If the new version closes during startup, the previous executable and configuration come back, and the app reopens with the message. The message only says the previous version was restored when that really happened.
- A new version that is slow to open (for example, while an antivirus scans it) is not treated as a failure: it finishes the update itself when its window opens.
- The outcome ("LocalCodePilot atualizado para a versão…" or the reason for the failure) appears when the app opens and stays visible for 12 seconds, without being replaced by the project scan notice.

The app only picks the file named exactly `LocalCodePilot-<version>-windows-x64.exe` and ignores the installer. Starting with alpha 9, the installer is named `LocalCodePilotSetup-<version>-windows-x64.exe`. Up to alpha 8 it was named `LocalCodePilot-<version>-windows-x64-setup.exe`, and the old rule, which accepted any `.exe` with that prefix, picked the installer and refused the update (#97). With the new name, alpha 7 and alpha 8 installs also pick the right file.

For a copy installed by the installer, the update runs the official installer itself, so the Windows program list and the uninstaller follow the version. The app treats the copy as installed when `unins000.exe` sits next to the executable **and** the installer's uninstall entry (`HKCU\...\Uninstall\{8B3C2F1E-6D4A-4C8E-9A51-3F2B7C1D9E40}_is1`) has `InstallLocation` set to the same folder; without both, or when the release does not publish the installer, it is treated as portable. The app downloads `LocalCodePilotSetup-<version>-windows-x64.exe` and checks its SHA-256 against `SHA256SUMS.txt` (signed with Ed25519). With the app closed, the updater keeps a copy of the executable and of the configuration and runs `/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP- /NOCANCEL /NOCLOSEAPPLICATIONS /NORESTARTAPPLICATIONS /DIR=<current folder> /LOG=<stage>\setup.log`. The installer does not close other programs: another open copy of the app makes the installation fail instead of being closed along with its projects. If it exits with a code other than 0 (or runs past 10 minutes), the updater checks the SHA-256 of the executable in the folder, restores the copy if it changed, keeps the installer log as `update-setup.log` in the configuration folder, and reopens the previous version with **A instalação não foi concluída** ("the installation did not finish"), with **Tentar de novo**, **Ver página oficial da versão** and, under **Detalhes técnicos**, the exit code and the log path. If the installer finishes but the new version does not open, the previous executable and configuration come back as in the portable flow; the support files and the version in the program list stay at the new version, and the message says so.

The download has no total time limit, so a slow connection that keeps receiving data finishes. It fails as interrupted only if no data arrives for 30 seconds, or if the connection closes before the announced size. The update notice and **Configurações > Atualizações** show the steps **Baixar › Verificar › Instalar › Reiniciar** (download, verify, install, restart); the current step has its own symbol and is bold, so it does not rely on color alone. During the download they show a bar and "Baixando a atualização · 42% · 6,3 de 15,0 MB"; when the server does not send the size, only the downloaded megabytes, with no bar or percentage. Once the file has been received, the app shows **Verificando a atualização...** and, after starting the updater, **Instalando a atualização...** for a little over a second before closing. Installation happens with the app closed, and the updater shows the **Atualizando o LocalCodePilot** window with the same four steps, an activity indicator and "Você pode fechar esta janela. A atualização continuará." (you can close this window; the update will continue): **Instalando a atualização...** while it replaces the executable or runs the installer (or **Aguardando o LocalCodePilot fechar...**, waiting for LocalCodePilot to close, when the app takes more than 3 seconds to close) and **Reiniciando o LocalCodePilot...** while it opens the new version and waits for its confirmation. The window has no buttons and never shows success or failure: it closes by itself, and the outcome shows in the app that reopens. Closing the window only hides it; the update runs on another thread until it finishes, and if the window cannot open, the updater goes on without it. Preparation folders older than 24 hours left by interrupted attempts in `%TEMP%\LocalCodePilot\updates` are removed when the app opens; recent folders and links are left untouched.

This flow works for the official `LocalCodePilot.exe` when its directory is writable. On Windows, when the executable is not named `LocalCodePilot.exe` (for example, the release's loose `.exe` run straight from Downloads), **Download update** opens the version's official installer (`LocalCodePilotSetup-<version>-windows-x64.exe`); only a release without an installer falls back to the zip. On macOS, **Download update** opens the matching universal DMG and application replacement remains manual. Development builds, Linux, and protected directories open the official release page as a fallback. Windows users on alpha 4 or older must install alpha 5 manually; later versions can be applied from the app.

**What's new after an update.** On the first start of a version newer than `ultima_versao_vista` (in `workspace-state.json`), or of a state saved by Alpha 10 or earlier without that field, the app shows **LocalCodePilot atualizado para {versão}** once. Closing it records the version. It never shows on a fresh install (no saved state), on the same version, or on an older one (a failed update that rolled back). The highlights come from `desktop/NOVIDADES.md`, built into the executable: 1 to 3 plain-text sentences per version. A test fails in CI when the app's version has no valid section, so every version bump adds its own.

### Usage statistics (optional telemetry, in preparation)

Phases 1 and 2 of the optional telemetry (T043 and T044). **In published versions it does not exist for users:** the executable has no collection endpoint, the option does not appear in Settings, no event is created and nothing is sent. The option only appears in a build made with `LOCALCODEPILOT_TELEMETRY_ENDPOINT` (for example, a local test receiver), and it starts **off**; it is never turned on by itself, not even after an update.

- **Consent:** Configurações (Settings) > Privacidade > **Compartilhar estatísticas de uso**. The choice is saved in `telemetria.json` in the configuration folder, with the safe write. Without the file, it is off.
- **Identification:** when turned on, the app creates a version 4 UUID from the system's random source (`ring`), never derived from hardware, the computer name or the user name, and a random 32-byte secret kept in the app's credential store (Credential Manager on Windows). The secret never leaves the computer except to prove a deletion request: each batch carries only its SHA-256 (`installation_key`), which the service registers with the first batch. Without the secret, knowing the UUID is not enough to send events as the installation or to delete its data. The UUID is a pseudonymous installation identifier, not a person. **Redefinir identificador** (reset identifier) creates a new UUID and secret.
- **Batch (contract v1):** `{ "schema_version": 1, "installation_key": "<64 hex>", "events": [...] }`. The app checks the batch against the contract before sending (`validate_batch`), with the same rules as the service; a batch outside the contract is dropped.
- **Events (contract v1):** `app_started`, `app_updated` (the version changed since the last report), `update_failed` (category only: `no_connection`, `invalid_response`, `download`, `verification`, `local`, `installer`), `project_started` (`result`: `success` or `failure`) and `project_stopped`. Fields: `schema_version`, `event_id` (UUID, for deduplication), `installation_id`, `event`, `app_version`, `os` (`windows`, `macos`, `linux`), `timestamp` (Unix seconds, by the computer's clock) and, when relevant, `result` or `category`. There is no free text: no project name, path, command, log, error message, environment variable, credential, computer or user name.
- **Sending:** in-memory queue only (at most 100 events; oldest dropped first), batches of up to 50 events and 16 KB, the first 30 s after the app opens and then at most one every 5 minutes, on a short-lived thread with a 5 s timeout. Up to 3 attempts with growing waits; then the batch is dropped. Nothing is written to disk and nothing blocks the interface or closing the app (the queue is dropped on exit).
- **Turning it off:** stops collection at once, drops the queue and ignores the answer of a request already on its way. Deleting data already received is the separate action below.
- **Excluir dados enviados (delete sent data):** under Ver dados coletados, with a confirmation. Collection stops at once; after the batch already on its way finishes (so nothing reaches the service after the deletion), the app sends `{installation_id, secret}` to the service's deletion address. Only a 2xx answer counts as a confirmed deletion: the app says so and forgets the identifier and the secret (turning the option on again creates a new installation, unrelated to the old one). Any other answer, a timeout or no connection keeps the identifier to try again and says the data may still be on the service. Deletion is idempotent: an installation that never sent a batch, or was already deleted, is confirmed too. **Redefinir identificador** does not delete data sent with the previous one.
- **Measured impact (2026-12-10, debug build, Windows 11, isolated instance):** 123.1 MB of memory without an endpoint and 123.6 MB with an endpoint, the option on and one batch sent; no noticeable difference when opening. Estimate: up to ~30 KB of memory with a full queue and one request of up to 16 KB every 5 minutes.
- **Collection service (phase 2):** private, outside this repository. It checks the same contract, limits size and frequency per installation, deduplicates by `event_id`, records the time of receipt, keeps no IP or raw body, and deletes events older than 90 days.
- **Pending:** publishing the service and phase 3 (maintainer's private dashboard; T045). Only after them does the option appear in published versions, with the privacy policy.

### Assisted environment setup (experimental)

- Diagnostics distinguish a missing runtime, an incompatible version, a missing package manager, project dependencies, and required PHP extensions.
- Before an installation runs, the interface presents a plan containing the command, package source, target version, administrator requirement, and possible `PATH` changes.
- Execution starts only after user confirmation, and its logs and result remain available for inspection.
- On Windows, initial providers can install Node.js, Python, PHP, and Java through `winget`. The Go and Dart providers have not been validated end to end.
- The PHP flow can prepare Composer through its verified official installer and diagnose extensions required by the project.
- The Python flow can create a local virtual environment before installing dependencies.
- npm, pnpm, Yarn, Bun, Composer, and Python dependency tools are selected from manifests, lockfiles, and local availability.
- Version compatibility follows the constraint declared by the project; a numerically newer version is not automatically accepted when the allowed range excludes it.
- For example, Python 3.13.5 is older than a 3.14 requirement. PHP 8.5 only satisfies a PHP 8.4 project when that project's constraint also allows the 8.5 series.
- After installation, the environment is checked again instead of being considered ready merely because the command exited.

### Experimental and under testing

- One-click startup and shutdown for each project's complete environment.
- Runtime and dependency checks before an environment starts.
- One-click installation of missing dependencies with the detected package manager.
- Live installation logs with diagnostics and a suggested correction when installation fails.
- Assisted migration for legacy Laravel versions as a recovery flow, with an isolated preview, confirmation, and manifest backups.
- Automatic selection among npm, pnpm, Yarn, and Bun from manifests and lockfiles.
- An action to open the application when a local URL is found in its logs.
- Each project's processes and containers on its page, with a terminal-style log viewer.
- Process restart, output clearing, and opening local URLs found in logs.
- Expected-port detection and automatic selection of the next free port for compatible Laravel, Django, PHP, and Node.js servers.
- The adjusted port is shown in the interface and process logs; commands that cannot be safely changed remain blocked.
- A service remains in the starting state until its port becomes available.
- Port monitoring during execution, with startup timeout, service-loss detection, and log-based suggestions.
- Local persistence for favorites, recent projects, ports, URLs, results, and the latest 200 log lines per service.
- A **Resume environment** action after reopening the app, without restarting processes automatically.
- Daily release checks with alpha-channel support and access to the official download.
- Conflicting-process identification on Windows, with confirmation before termination.
- Command detection for Cargo, npm, Composer, PHP, Laravel, Lumen, Django, Python, and Java, plus initial Go, Dart, and Flutter recognition.
- Manual process start and stop controls in the desktop interface.
- Process state, PID, and basic output display.
- Commands launched from the correct module directory in monorepos.
- Managed-process termination when the application closes.

Process management is still at an early stage. Before using it with important projects, verify the command and working directory shown in the interface. Process-tree handling outside Windows is not finished yet.

On the project list and each project's page, LocalCodePilot identifies commands from project files and reports whether the environment is ready, missing a runtime, or missing dependencies. For integrated ecosystems, **Instalar dependências** runs the detected package manager in the background. Before confirmation, users should be able to inspect the command, package source, version, administrator requirement, and possible `PATH` changes. **Iniciar** starts services classified as executable, and **Abrir aplicação** should only be offered when a valid local URL exists. Because this area is still experimental, always verify the displayed command and working directory.

Services with a local HTTP URL are checked in the background every ten seconds, with a three-second timeout per request. On each project's page, **O que roda** shows the HTTP status code and response time; `2xx` and `3xx` responses are healthy, `4xx` and `5xx` responses require attention, and connection failures appear as **HTTP sem resposta**. Redirects are not followed, and an HTTP failure does not stop the process: port availability remains the service lifecycle signal. A URL printed in logs does not make a service available before its port opens. On Windows, native executables launch directly; stopping a managed service also terminates its child processes.

### Known limitations

- On Windows without long path support (the default), no program starts in a folder whose path passes 260 characters, not even from a terminal. The app says so and suggests moving the project to a shorter path, such as `C:\projetos`.
- Automatic association among a product's frontend, API, workers, and other microservices is not implemented yet.
- Automatic browser opening depends on a confirmed URL and needs broader regression testing.
- PHP, JavaScript, and static-site classification is being expanded with real projects; verify the command before running ambiguous projects.
- Runtime installation, `PATH` changes, and administrator-level commands require explicit user confirmation.

### Work in progress

Version `1.0.0-rc.3` has primary support on Windows. On 2026-12-24, on Windows 11, the Laravel/PHP (with SQLite, MySQL, MariaDB, and PostgreSQL), Node, Python, Rust, Docker Compose, and custom command workflows were run end to end through the interface on this version's code, with the test record preserved in all three databases after closing and reopening the app; the Compose name collision protection passed the real test with Docker; the in-app update from 1.0.0-rc.1 to 1.0.0-rc.2 completed with the projects preserved. Earlier, on 2026-12-22 and 2026-12-23, Podman (including starting the engine after confirmation) and the update from 1.0.0-alpha.2 with favorites, commands, and database preserved were validated on 1.0.0-beta.1. The universal macOS DMG goes through automated validation in CI and was not tested on a real Mac by the team. Linux is covered by automated tests in CI and has no package.

- Framework detection and richer project metadata.
- End-to-end execution and opening support for Go, Dart, and Flutter.
- More fixtures and regression tests for PHP, JavaScript, and static-site classification.
- More precise diagnostics for PostgreSQL, MySQL, MariaDB, and SQL Server connections, with guidance for user-managed setup.
- Improvements to installation and assisted-migration history.
- Code signing and a secure installer to strengthen the integrated update flow.
- Continuous filesystem change monitoring.
- New-project creation assistant.
- Accessibility and user-experience improvements.
- Manual validation of the universal DMG, installation, and first launch on Intel and Apple Silicon Macs.

### Documentation rule

Every fix, behavior change, or feature added to LocalCodePilot must update this README in the same commit, keeping the current product state clear for users and contributors. The detailed history of each version must also be recorded in [CHANGELOG.md](../CHANGELOG.md); longer technical documentation may live under `docs/`, with a link from this README.

Public documentation must be limited to using, developing, and contributing to the product. Administrative procedures, credentials, and private maintainer configuration remain only in local files ignored by Git.

### Architecture

```text
LocalCodePilot
├── core/       # domain: projects, runtimes, processes, ports, environments
├── platform/   # filesystem and operating-system integrations
├── runtime/    # runtime and technology detection
├── services/   # models and future local-service integrations
├── cli/        # command-line interface
└── desktop/    # native graphical interface
```

Dependencies point inward and keep the domain independent:

```text
Desktop ─┐
CLI ─────┼──> Core
Daemon ──┤      ↑
Cloud ───┘      ├── Runtime
                ├── Platform
                └── Services
```

The `core` does not depend on the graphical interface or operating-system APIs. `platform`, `runtime`, and `services` provide capabilities consumed by the outer interfaces.

### Requirements

- Rust and Cargo installed through [rustup](https://rustup.rs/).
- A toolchain compatible with Rust 2024.
- Native dependencies required by `eframe` on the target platform.

Verify the installation:

```powershell
rustc --version
cargo --version
```

### Run the desktop application

From the repository root:

```powershell
cargo run
```

The desktop is the workspace's default member. The explicit equivalent is:

```powershell
cargo run -p localcodepilot-desktop
```

### Use the CLI

Display local environment information:

```powershell
cargo run -p localcodepilot-cli -- status
```

Automatically discover projects:

```powershell
cargo run -p localcodepilot-cli -- scan
```

Inspect a specific directory:

```powershell
cargo run -p localcodepilot-cli -- inspect .
```

### Development and quality checks

```powershell
cargo fmt --check
cargo check --workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

To check changes automatically without restarting the desktop window:

```powershell
cargo watch -x "check -p localcodepilot-desktop"
```

#### Testing the update between two versions (Windows)

```powershell
.\scripts\e2e-update-windows.ps1                      # every scenario
.\scripts\e2e-update-windows.ps1 -Cenario sucesso,rollback -Recompilar
```

The script builds the same commit as `0.4.0-alpha.90` and `0.4.0-alpha.91` with the `update-test-feed` feature, and serves a fake release from a local server (`desktop/examples/update_test_feed.rs`, on `127.0.0.1` only). It then clicks **Atualizar agora** through UI Automation and checks the final executable, leftovers, the journal and the on-screen text by itself. The scenarios are:

- `sucesso` (success);
- `sha-errado` (wrong SHA-256);
- `queda-no-meio` (the server goes down during the download);
- `rollback` (the new version closes at startup);
- `confirmacao-lenta` (the new version takes longer than the helper waits; the test closes the updater window midway and checks that the update goes on);
- `fechamento-lento` (the app is slow to close, and the updater window says it is waiting);
- `sem-conexao` (no connection);
- `assinatura-invalida` (checksums signed with another key).

Everything runs in a disposable folder (`-Pasta`, by default `%TEMP%\lcp-e2e-update`) with its own `APPDATA`, `LOCALAPPDATA`, `TEMP` and install folder. The script only stops processes running from that folder.

The `update-test-feed` feature is off by default. With it, the `LOCALCODEPILOT_TEST_FEED` variable accepts only `http://127.0.0.1:<port>` or `http://localhost:<port>`. It **never reaches a release**, for three reasons:

- a `--release` build with the feature does not compile;
- the release workflow checks that the published executables do not contain the feed;
- without the feature, the variable is ignored.

### Production build

```powershell
cargo build --release --workspace
```

On Windows, binaries are generated under `target\release\`.

On macOS, the validation workflow builds a universal binary, uses `lipo` to confirm both Intel and Apple Silicon architectures, and runs `scripts/package-macos.sh` to create and verify the DMG. This artifact remains validation-only until it has been tested on a real Mac.

### Contributing

The project is still defining its APIs and main workflows. Before implementing a large feature, open an issue or clearly describe the proposal so it can be aligned with the separation between domain, platform, and interfaces.

Before submitting changes, run the formatting, testing, and Clippy commands shown above.
