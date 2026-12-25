# Novidades do LocalCodePilot

O app mostra esta lista uma vez depois de atualizar, em "LocalCodePilot atualizado para {versão}", e de novo em Configurações > Atualizações > Ver novidades. Ela fica dentro do executável: aparece com ou sem internet.

**Ao mudar a versão do app**, acrescente a seção dela no topo:

- título `## {versão}`, exatamente como em `Cargo.toml`;
- de 1 a 3 linhas `- frase`, em texto simples (sem Markdown nem links), com até 120 caracteres cada;
- as mesmas novidades da seção "Novidades" das notas da release, sem os detalhes.

O CI falha se a versão do app não tiver a sua seção válida aqui.

## 1.0.0-rc.3

- Iniciar sobe serviços de perfis e de mais de um arquivo Compose no projeto.
- Ao fechar com projetos rodando, o app mostra quais vão parar e pede confirmação.
- Ambientes de projetos: inicie e pare vários projetos juntos, na ordem que você escolher.

## 1.0.0-rc.2

- A lista de Projetos responde mais rápido com muitos projetos.
- A janela abre mais rápido, sem esperar a leitura do PATH do Windows.
- Se o app ficar lento, o arquivo lentidao.log mostra onde; envie-o para pedir suporte.

## 1.0.0-rc.1

- Pastas desconectadas continuam configuradas; uma pasta ilegível não interrompe a busca nas outras.
- Iniciar pode instalar as dependências que faltam, com sua confirmação, e depois iniciar o projeto.
- Durante o preparo do banco de dados, você pode selecionar Cancelar o preparo.

## 1.0.0-beta.1

- Bancos configurados por URL de conexão (Prisma, Symfony, Rails) e pelos nomes de Node são reconhecidos.
- Docker e Podman mostram Iniciando até o app confirmar que o motor ligou.
- Telas mais alinhadas, com títulos e cores consistentes.

## 1.0.0-alpha.3

- PostgreSQL sem senha: o app pode criar e salvar uma senha, após sua confirmação.
- Menos uso de CPU com projetos rodando.
- O que roda mostra Rodando, Parado, Iniciando ou Com problema.

## 1.0.0-alpha.2

- Altere os dados de conexão do banco pelo app, confira o resultado e desfaça a alteração se precisar.
- Ambiente destaca conexões com problema; avisos mostram quais projetos impedem uma ação.
- Encontre mais rápido a ajuda para um projeto com problema.

## 1.0.0-alpha.1

- Encontre seus projetos em uma lista, com busca, estado e próxima ação.
- Abra um projeto para ver o que roda, banco de dados, logs e detalhes técnicos.
- Exporte um diagnóstico para pedir ajuda. Confira o arquivo antes de compartilhar.

## 0.4.0-alpha.10

- Banco de dados conectado de verdade: o app testa o login com os dados de acesso do próprio projeto.
- No Windows, Iniciar prepara PostgreSQL, MySQL e MariaDB para o projeto, com confirmação.
- A atualização usa o instalador oficial, e a janela "Atualizando o LocalCodePilot" acompanha o reinício.
