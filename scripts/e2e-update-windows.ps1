<#
.SYNOPSIS
    Testa a atualização pelo app entre duas versões, numa pasta descartável (Windows).

.DESCRIPTION
    Compila o mesmo commit como duas versões de teste (0.4.0-alpha.90 e
    0.4.0-alpha.91), com a feature update-test-feed, que nunca entra numa
    release. Depois roda cada cenário com um feed de releases local
    (desktop/examples/update_test_feed.rs), clica em "Atualizar agora" pela
    UI Automation (por PID, sem mouse) e confere o resultado sozinho.

    Tudo fica na pasta -Pasta: instalação, APPDATA, LOCALAPPDATA e TEMP
    isolados. O app instalado de verdade e as configurações reais não são
    tocados. O script só encerra processos que rodam de dentro dessa pasta.

    Cenários:
      sucesso            a versão nova abre e mostra que foi atualizada;
      sha-errado         o SHA-256 publicado não confere: nada é trocado;
      queda-no-meio      o servidor cai durante o download: nada é trocado;
      rollback           a versão nova fecha ao iniciar: a anterior volta;
      confirmacao-lenta  a versão nova demora mais que a espera do atualizador;
      fechamento-lento   o app demora a fechar: a janela do atualizador diz que está aguardando;
      sem-conexao        o feed não responde: nenhum aviso de atualização;
      assinatura-invalida  os checksums foram assinados com outra chave: nada é baixado nem trocado;
      processos-ativos   com um projeto rodando, pergunta antes de baixar; Agora não mantém tudo;
      processo-durante-download  projeto iniciado no meio do download: pergunta de novo antes de fechar.
      instalador-sucesso   instalado pelo instalador (Inno): atualiza rodando o instalador novo em silêncio;
      instalador-falha     o instalador novo não conclui: a versão anterior reabre com Tentar de novo e Detalhes técnicos;
      instalador-nao-abriu a versão instalada não abre: a anterior volta, e a lista de programas mostra a nova.

    Dados do usuário (sucesso e rollback): antes de abrir a versão antiga, o
    script grava no APPDATA isolado um favorito, um comando personalizado e uma
    confirmação de comando. Antes de "Atualizar agora", confere que eles estão
    gravados. No fim, aprova só se a versão que ficou aberta manteve os mesmos
    valores, com uma checagem separada para cada um. O relatório mostra só
    verdadeiro ou falso, nunca o conteúdo das configurações. Para rodar só esses
    dois cenários: -Cenario sucesso,rollback.
    Fora desta automação: banco de dados com registro conhecido (exige baixar
    o servidor), troca entre versões publicadas, instalador e macOS. Esses
    casos ficam no roteiro manual.

    Os cenários do instalador precisam do Inno Setup 6. O instalador de teste usa
    outro AppId e não cria atalhos; a entrada dele em Aplicativos instalados é
    removida no fim de cada cenário.

    As versões de teste confiam numa chave Ed25519 descartável, gerada na
    pasta do teste com o OpenSSL (o do Git for Windows serve), nunca na chave
    das releases.

.EXAMPLE
    .\scripts\e2e-update-windows.ps1
    .\scripts\e2e-update-windows.ps1 -Cenario sucesso,rollback -Recompilar
#>
param(
    [ValidateSet('todos', 'sucesso', 'sha-errado', 'queda-no-meio', 'rollback', 'confirmacao-lenta', 'fechamento-lento', 'sem-conexao', 'assinatura-invalida', 'processos-ativos', 'processo-durante-download', 'instalador-sucesso', 'instalador-falha', 'instalador-nao-abriu')]
    [string[]]$Cenario = @('todos'),
    [string]$Pasta = (Join-Path ([IO.Path]::GetTempPath()) 'lcp-e2e-update'),
    [switch]$Recompilar,
    # Pasta para salvar a janela de cada falha de download, com "Detalhes técnicos" aberto.
    [string]$Capturas = ''
)

Set-StrictMode -Version 3
$ErrorActionPreference = 'Stop'

$repositorio = Split-Path -Parent $PSScriptRoot
$versaoAntiga = '0.4.0-alpha.90'
$versaoNova = '0.4.0-alpha.91'
# Versão do pacote, que a janela de novidades usa (as duas acima existem só para o atualizador).
$versaoDoPacote = [regex]::Match((Get-Content -LiteralPath (Join-Path $repositorio 'Cargo.toml') -Raw), '(?m)^version = "([^"]+)"').Groups[1].Value
if (-not $versaoDoPacote) { throw 'Não encontrei a versão do pacote no Cargo.toml.' }
# AppId do instalador descartável: nunca o da instalação real.
$appIdDoTeste = '{7D1E2E57-0A11-4C0D-8E2E-5E7E57A1B2C3}'
$todos = @('sucesso', 'sha-errado', 'queda-no-meio', 'rollback', 'confirmacao-lenta', 'fechamento-lento', 'sem-conexao', 'assinatura-invalida', 'processos-ativos', 'processo-durante-download', 'instalador-sucesso', 'instalador-falha', 'instalador-nao-abriu')
if ($Cenario -contains 'todos') { $Cenario = $todos }

Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Drawing
$uia = [System.Windows.Automation.AutomationElement]

# --- Pasta descartável -------------------------------------------------------

$marcador = '.lcp-e2e-update'
$Pasta = [IO.Path]::GetFullPath($Pasta)
if ($Pasta.TrimEnd('\') -eq ([IO.Path]::GetPathRoot($Pasta)).TrimEnd('\')) {
    throw "A pasta do teste não pode ser a raiz de um disco ($Pasta). Escolha uma subpasta com -Pasta."
}
if ((Test-Path -LiteralPath $Pasta) -and (Get-ChildItem -LiteralPath $Pasta -Force | Select-Object -First 1) -and
    -not (Test-Path -LiteralPath (Join-Path $Pasta $marcador))) {
    throw "A pasta $Pasta já existe e não foi criada por este script. Escolha outra com -Pasta."
}
New-Item -ItemType Directory -Force $Pasta | Out-Null
Set-Content -LiteralPath (Join-Path $Pasta $marcador) -Value 'pasta descartável do teste de atualização' -Encoding UTF8
$binarios = New-Item -ItemType Directory -Force (Join-Path $Pasta 'bin')

# Prefixo com o separador no fim: "C:\teste\e2e\" não casa com "C:\teste\e2e-outro\".
$prefixoDaPasta = $Pasta.TrimEnd('\') + '\'

function Test-DentroDaPasta([string]$Caminho) {
    $Caminho -and [IO.Path]::GetFullPath($Caminho).StartsWith($prefixoDaPasta, [StringComparison]::OrdinalIgnoreCase)
}

function Stop-ProcessosDaPasta {
    Get-Process -ErrorAction SilentlyContinue |
        Where-Object { try { Test-DentroDaPasta $_.Path } catch { $false } } |
        ForEach-Object { Stop-Process -Id $_.Id -Force -ErrorAction SilentlyContinue }
}

# --- Compilação das versões de teste ----------------------------------------

function Invoke-Cargo([string[]]$Argumentos) {
    Push-Location $repositorio
    $preferencia = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        & cargo @Argumentos
        if ($LASTEXITCODE -ne 0) { throw "cargo $($Argumentos -join ' ') falhou com código $LASTEXITCODE." }
    }
    finally {
        $ErrorActionPreference = $preferencia
        Pop-Location
    }
}

# --- Chaves de assinatura descartáveis ----------------------------------------

$comandoOpenssl = Get-Command openssl -ErrorAction SilentlyContinue
$openssl = if ($comandoOpenssl) { $comandoOpenssl.Source } else { Join-Path $env:ProgramFiles 'Git\usr\bin\openssl.exe' }
if (-not (Test-Path -LiteralPath $openssl)) { throw 'O OpenSSL não foi encontrado (instale o Git for Windows).' }
$chaves = New-Item -ItemType Directory -Force (Join-Path $Pasta 'chaves-de-teste')

function Get-Chave([string]$Nome) {
    $privada = Join-Path $chaves.FullName "$Nome.pem"
    if (-not (Test-Path -LiteralPath $privada)) {
        & $openssl genpkey -algorithm ed25519 -out $privada
        if ($LASTEXITCODE -ne 0) { throw "Não foi possível gerar a chave de teste $Nome." }
        # As versões já compiladas confiam na chave anterior.
        Get-ChildItem -LiteralPath $binarios -Filter '*.exe' | Where-Object Name -ne 'update_test_feed.exe' | Remove-Item -Force
    }
    $der = Join-Path $chaves.FullName "$Nome.pub.der"
    & $openssl pkey -in $privada -pubout -outform DER -out $der
    $bytes = [IO.File]::ReadAllBytes($der)
    [pscustomobject]@{ Privada = $privada; Publica = (($bytes[12..43] | ForEach-Object { $_.ToString('x2') }) -join '') }
}

function Set-Assinatura([string]$Checksums, [string]$Privada) {
    & $openssl pkeyutl -sign -inkey $Privada -rawin -in $Checksums -out "$Checksums.sig"
    if ($LASTEXITCODE -ne 0) { throw 'Não foi possível assinar os checksums de teste.' }
}

$chaveDoTeste = Get-Chave 'feed'
$outraChave = Get-Chave 'outra'

$alvoCargo = (& cargo metadata --format-version 1 --no-deps --manifest-path (Join-Path $repositorio 'Cargo.toml') | ConvertFrom-Json).target_directory

# Com -Recompilar, cada binário é compilado uma vez por execução, não por cenário.
$compiladosNestaExecucao = @{}

function Test-Contem([string]$Arquivo, [string]$Texto) {
    [Text.Encoding]::GetEncoding(28591).GetString([IO.File]::ReadAllBytes($Arquivo)).Contains($Texto)
}

# Dados do usuário que a atualização tem que manter (T049): um favorito, um comando
# personalizado e uma confirmação de comando, no formato que o app grava.
function New-DadosDoUsuario([string]$PastaDoProjeto, [string]$VersaoVista) {
    [ordered]@{
        schema_version     = 3
        favorite_projects  = @($PastaDoProjeto)
        custom_commands    = @([ordered]@{
                project = $PastaDoProjeto; name = 'Servidor de teste'; program = 'python'
                args = @('servidor.py', '--porta', '5799'); folder = ''; port = 5799
            })
        confirmed_commands = @('e2e0' + ('5a' * 30))
        # Quem já usa o app tem a versão vista gravada: a do pacote, não a versão de teste do
        # atualizador. Sem ela, o estado parece de uma versão antiga e as novidades abrem no
        # lugar do aviso de atualização.
        ultima_versao_vista = $VersaoVista
    }
}

# Compara valores, não só a existência do arquivo. Devolve só verdadeiro ou falso por item:
# o conteúdo das configurações nunca vai para o relatório.
function Test-DadosDoUsuario([string]$Arquivo, $Esperado) {
    $resultado = [ordered]@{ 'favorito preservado' = $false; 'comando personalizado preservado' = $false; 'confirmação de comando preservada' = $false }
    try {
        $estado = [IO.File]::ReadAllText($Arquivo, [Text.Encoding]::UTF8) | ConvertFrom-Json
        $resultado['favorito preservado'] = @($estado.favorite_projects) -contains $Esperado.favorite_projects[0]
        $comando = $Esperado.custom_commands[0]
        $resultado['comando personalizado preservado'] = @($estado.custom_commands | Where-Object {
                $_.project -eq $comando.project -and $_.name -eq $comando.name -and $_.program -eq $comando.program -and
                ((@($_.args) -join "`n") -eq ($comando.args -join "`n")) -and $_.folder -eq $comando.folder -and $_.port -eq $comando.port
            }).Count -eq 1
        $resultado['confirmação de comando preservada'] = @($estado.confirmed_commands) -contains $Esperado.confirmed_commands[0]
    }
    catch {}
    $resultado
}

function Test-Pronto([string]$Destino) {
    (Test-Path -LiteralPath $Destino) -and (-not $Recompilar -or $compiladosNestaExecucao.ContainsKey($Destino))
}

function Get-Variante([string]$Nome, [string]$Versao, [string]$Inicio) {
    $destino = Join-Path $binarios "$Nome.exe"
    # Versões compiladas antes do teste do instalador não conhecem o AppId de teste.
    if ((Test-Pronto $destino) -and (Test-Contem $destino $appIdDoTeste)) { return $destino }
    Write-Host "Compilando $Nome ($Versao$(if ($Inicio) { ", início: $Inicio" }))..."
    $env:LOCALCODEPILOT_TEST_VERSION = $Versao
    $env:LOCALCODEPILOT_TEST_SIGNING_KEY = $chaveDoTeste.Publica
    $env:LOCALCODEPILOT_TEST_INNO_APPID = $appIdDoTeste
    if ($Inicio) { $env:LOCALCODEPILOT_TEST_STARTUP = $Inicio } else { Remove-Item Env:LOCALCODEPILOT_TEST_STARTUP -ErrorAction SilentlyContinue }
    try {
        Invoke-Cargo @('build', '-p', 'localcodepilot-desktop', '--locked', '--features', 'update-test-feed')
    }
    finally {
        Remove-Item Env:LOCALCODEPILOT_TEST_VERSION, Env:LOCALCODEPILOT_TEST_STARTUP, Env:LOCALCODEPILOT_TEST_SIGNING_KEY, Env:LOCALCODEPILOT_TEST_INNO_APPID -ErrorAction SilentlyContinue
    }
    $compilado = Join-Path $alvoCargo 'debug\localcodepilot-desktop.exe'
    $texto = [Text.Encoding]::GetEncoding(28591).GetString([IO.File]::ReadAllBytes($compilado))
    if (-not $texto.Contains($Versao) -or -not $texto.Contains('LOCALCODEPILOT_TEST_FEED') -or -not $texto.Contains($appIdDoTeste)) {
        throw "O executável compilado não é a versão de teste $Versao com o feed local."
    }
    Copy-Item -LiteralPath $compilado -Destination $destino -Force
    $compiladosNestaExecucao[$destino] = $true
    $destino
}

function Get-Servidor {
    $destino = Join-Path $binarios 'update_test_feed.exe'
    if (Test-Pronto $destino) { return $destino }
    Invoke-Cargo @('build', '-p', 'localcodepilot-desktop', '--locked', '--example', 'update_test_feed')
    Copy-Item -LiteralPath (Join-Path $alvoCargo 'debug\examples\update_test_feed.exe') -Destination $destino -Force
    $compiladosNestaExecucao[$destino] = $true
    $destino
}

# --- Interface pela UI Automation (por PID) ---------------------------------

function Get-Janela([int]$ProcessId) {
    $condicao = New-Object System.Windows.Automation.PropertyCondition($uia::ProcessIdProperty, $ProcessId)
    $uia::RootElement.FindFirst([System.Windows.Automation.TreeScope]::Children, $condicao)
}

function Get-TextosNaTela([int]$ProcessId) {
    try {
        $janela = Get-Janela $ProcessId
        if (-not $janela) { return @() }
        @($janela.FindAll([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.Condition]::TrueCondition) |
            ForEach-Object { $_.Current.Name } | Where-Object { $_ } | Select-Object -Unique)
    }
    catch { @() }
}

function Find-Botao([int]$ProcessId, [string]$Nome) {
    try {
        $janela = Get-Janela $ProcessId
        if (-not $janela) { return $null }
        $condicao = New-Object System.Windows.Automation.PropertyCondition($uia::NameProperty, $Nome)
        $janela.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $condicao)
    }
    catch { $null }
}

function Save-Janela([int]$ProcessId, [string]$Arquivo) {
    # A janela do atualizador pode fechar a qualquer momento: sem ela, não há captura.
    try { Save-JanelaAgora $ProcessId $Arquivo } catch {}
}

function Save-JanelaAgora([int]$ProcessId, [string]$Arquivo) {
    $janela = Get-Janela $ProcessId
    if (-not $janela) { return }
    if (-not ('E2eJanela' -as [type])) {
        Add-Type 'using System; using System.Runtime.InteropServices; public static class E2eJanela { [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h); }'
    }
    [E2eJanela]::SetForegroundWindow([IntPtr]$janela.Current.NativeWindowHandle) | Out-Null
    Start-Sleep -Milliseconds 600
    $r = $janela.Current.BoundingRectangle
    if ([double]::IsInfinity($r.X) -or $r.Width -le 0) { return }
    $imagem = New-Object System.Drawing.Bitmap ([int]$r.Width), ([int]$r.Height)
    $grafico = [System.Drawing.Graphics]::FromImage($imagem)
    $grafico.CopyFromScreen([int]$r.X, [int]$r.Y, 0, 0, $imagem.Size)
    $imagem.Save($Arquivo)
    $grafico.Dispose(); $imagem.Dispose()
}

function Invoke-Botao($Elemento) {
    if (-not $Elemento) { throw 'Botão não encontrado.' }
    $padroes = $Elemento.GetSupportedPatterns() | ForEach-Object { $_.ProgrammaticName }
    if ($padroes -contains 'InvokePatternIdentifiers.Pattern') {
        $Elemento.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
    }
    else { $Elemento.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Toggle() }
}

# Frase de abertura das notas de release do cenário de sucesso (vira o resumo do aviso).
$resumoDoTeste = '**Atualização de teste com resumo das novidades.**'

# O servidor do projeto descartável (node <script>), identificado pelo nome do script.
$scriptDoProjeto = 'lcp-e2e-servidor.js'
function Get-ProcessoDoProjeto {
    @(Get-CimInstance Win32_Process -Filter "Name='node.exe'" -ErrorAction SilentlyContinue |
        Where-Object { $_.CommandLine -like "*$scriptDoProjeto*" })
}

# Inicia o projeto descartável pelo cartão e confirma o primeiro uso do comando.
function Start-ProjetoDeTeste([int]$ProcessId) {
    $janela = Get-Janela $ProcessId
    $porNome = New-Object System.Windows.Automation.PropertyCondition($uia::NameProperty, 'Iniciar')
    # Na lista de Projetos o botão diz o projeto ("Iniciar loja", T038.02); a confirmação diz só "Iniciar".
    $todos = [System.Windows.Automation.Condition]::TrueCondition
    $iniciar = Wait-Ate { @($janela.FindAll([System.Windows.Automation.TreeScope]::Descendants, $todos)) | Where-Object { $_.Current.Name -like 'Iniciar *' } | Select-Object -First 1 } 30
    Invoke-Botao $iniciar
    Start-Sleep -Milliseconds 1500
    $confirmar = @($janela.FindAll([System.Windows.Automation.TreeScope]::Descendants, $porNome)) | Select-Object -Last 1
    if ($confirmar) { Invoke-Botao $confirmar }
    [bool](Wait-Ate { if (@(Get-ProcessoDoProjeto).Count -gt 0 -and ((Get-TextosNaTela $ProcessId) -contains 'Rodando')) { $true } } 30)
}

function Wait-Ate([scriptblock]$Condicao, [int]$Segundos) {
    $limite = (Get-Date).AddSeconds($Segundos)
    while ((Get-Date) -lt $limite) {
        $valor = & $Condicao
        if ($valor) { return $valor }
        Start-Sleep -Milliseconds 500
    }
    $null
}

# A janela do atualizador (T002.11): o atualizador roda da pasta TEMP do cenário.
# Guarda o título e os textos vistos e salva uma captura de cada estado.
$tituloDoAtualizador = 'Atualizando o LocalCodePilot'
$avisoDoAtualizador = 'Você pode fechar esta janela. A atualização continuará.'
$estadosDoAtualizador = [ordered]@{
    'Instalando a atualização...'           = 'instalando'
    'Aguardando o LocalCodePilot fechar...' = 'aguardando'
    'Reiniciando o LocalCodePilot...'       = 'reiniciando'
}
# -FecharEm: ao ver esse estado, fecha a janela (como o X) e confere que o atualizador continua.
function Watch-Atualizador([string]$PastaTemp, [hashtable]$Vistos, [string]$Prefixo, [string]$FecharEm = '') {
    $processos = @(Get-Process -ErrorAction SilentlyContinue | Where-Object { try { $_.Path -like "$PastaTemp\*" } catch { $false } })
    foreach ($processo in $processos) {
        $janela = try { Get-Janela $processo.Id } catch { $null }
        if (-not $janela) { continue }
        $Vistos["titulo:$($janela.Current.Name)"] = $true
        $textos = Get-TextosNaTela $processo.Id
        foreach ($texto in $textos) { $Vistos[$texto] = $true }
        if ($Capturas) {
            foreach ($estado in $estadosDoAtualizador.Keys) {
                $arquivo = "$Prefixo-$($estadosDoAtualizador[$estado]).png"
                if (($textos -contains $estado) -and -not $Vistos.ContainsKey("captura:$arquivo")) {
                    New-Item -ItemType Directory -Force $Capturas | Out-Null
                    Save-Janela $processo.Id (Join-Path $Capturas $arquivo)
                    $Vistos["captura:$arquivo"] = $true
                }
            }
        }
        if ($FecharEm -and ($textos -contains $FecharEm) -and -not $Vistos.ContainsKey('fechada:janela')) {
            $janela.GetCurrentPattern([System.Windows.Automation.WindowPattern]::Pattern).Close()
            $Vistos['fechada:janela'] = $true
            # A janela some e o processo do atualizador continua (ele espera a versão nova).
            $semJanela = [bool](Wait-Ate { -not (Get-Janela $processo.Id) } 5)
            $processo.Refresh()
            $Vistos['fechada:diagnostico'] = "sem janela: $semJanela; processo encerrado: $($processo.HasExited)"
            $Vistos['fechada:atualizador continuou sem janela'] = $semJanela -and -not $processo.HasExited
        }
    }
}

# --- Um cenário --------------------------------------------------------------

function Invoke-Cenario([string]$Nome) {
    if ($Nome -like 'instalador-*') { return Invoke-CenarioInstalador $Nome }
    Stop-ProcessosDaPasta
    $raiz = Join-Path $Pasta $Nome
    if (Test-Path -LiteralPath $raiz) { Remove-Item -LiteralPath $raiz -Recurse -Force }
    $instalacao = New-Item -ItemType Directory -Force (Join-Path $raiz 'instalacao')
    $appdata = New-Item -ItemType Directory -Force (Join-Path $raiz 'appdata')
    $localappdata = New-Item -ItemType Directory -Force (Join-Path $raiz 'localappdata')
    $temp = New-Item -ItemType Directory -Force (Join-Path $raiz 'temp')
    $projetos = New-Item -ItemType Directory -Force (Join-Path $raiz 'projetos-vazios')
    $configuracoes = New-Item -ItemType Directory -Force (Join-Path $appdata 'LocalCodePilot')
    # A varredura olha só uma pasta vazia, nunca os projetos reais.
    Set-Content -LiteralPath (Join-Path $configuracoes 'scan-roots.txt') -Value $projetos.FullName -Encoding ascii
    $arquivoDeEstado = Join-Path $configuracoes.FullName 'workspace-state.json'
    $dadosDoUsuario = $null
    if ($Nome -in 'sucesso', 'rollback') {
        # Pasta do favorito dentro do cenário, no formato de caminho que o catálogo grava.
        $pastaFavorita = New-Item -ItemType Directory -Force (Join-Path $projetos.FullName 'site-favorito')
        $dadosDoUsuario = New-DadosDoUsuario "\\?\$($pastaFavorita.FullName)" $versaoDoPacote
        [IO.File]::WriteAllText($arquivoDeEstado, (ConvertTo-Json $dadosDoUsuario -Depth 5), (New-Object Text.UTF8Encoding $false))
    }
    $comProjeto = $Nome -in 'processos-ativos', 'processo-durante-download'
    if ($comProjeto) {
        # Projeto descartável, sem dependências: um servidor Node que fica rodando.
        $projeto = New-Item -ItemType Directory -Force (Join-Path $projetos.FullName 'api-exemplo')
        Set-Content -LiteralPath (Join-Path $projeto.FullName 'package.json') -Encoding ascii `
            -Value "{`"name`":`"api-exemplo`",`"version`":`"1.0.0`",`"private`":true,`"scripts`":{`"dev`":`"node $scriptDoProjeto`"}}"
        Set-Content -LiteralPath (Join-Path $projeto.FullName $scriptDoProjeto) -Encoding ascii `
            -Value 'require("http").createServer((q, r) => r.end("ok")).listen(0, () => console.log("pronto"));'
    }

    $antiga = Get-Variante 'antiga' $versaoAntiga ''
    $inicioDaNova = switch ($Nome) { 'rollback' { 'fail' } 'confirmacao-lenta' { 'slow' } default { '' } }
    $nova = Get-Variante "nova$(if ($inicioDaNova) { "-$inicioDaNova" })" $versaoNova $inicioDaNova
    $alvo = Join-Path $instalacao 'LocalCodePilot.exe'
    Copy-Item -LiteralPath $antiga -Destination $alvo
    $shaAntiga = (Get-FileHash -LiteralPath $antiga -Algorithm SHA256).Hash.ToLowerInvariant()
    $shaNova = (Get-FileHash -LiteralPath $nova -Algorithm SHA256).Hash.ToLowerInvariant()

    # Feed local: lista de releases, executável e SHA256SUMS.txt.
    $servidor = $null
    $feed = New-Item -ItemType Directory -Force (Join-Path $raiz 'feed')
    $tag = "v$versaoNova"
    $assets = New-Item -ItemType Directory -Force (Join-Path $feed.FullName "download\$tag")
    $nomeExe = "LocalCodePilot-$versaoNova-windows-x64.exe"
    Copy-Item -LiteralPath $nova -Destination (Join-Path $assets.FullName $nomeExe)
    $shaPublicado = if ($Nome -eq 'sha-errado') { 'ab' * 32 } else { $shaNova }
    $checksums = Join-Path $assets.FullName 'SHA256SUMS.txt'
    Set-Content -LiteralPath $checksums -Value "$shaPublicado  $nomeExe" -Encoding ascii
    Set-Assinatura $checksums $(if ($Nome -eq 'assinatura-invalida') { $outraChave.Privada } else { $chaveDoTeste.Privada })
    if ($Nome -eq 'sem-conexao') {
        $base = 'http://127.0.0.1:9'
    }
    else {
        $arquivoPorta = Join-Path $raiz 'porta.txt'
        $argumentos = @('--dir', "`"$($feed.FullName)`"", '--port', '0', '--port-file', "`"$arquivoPorta`"")
        if ($Nome -eq 'queda-no-meio') { $argumentos += @('--drop-after-bytes', '1048576') }
        # Download lento, para dar tempo de iniciar um projeto no meio dele.
        if ($Nome -eq 'processo-durante-download') { $argumentos += @('--bytes-per-second', '3000000') }
        $servidor = Start-Process -FilePath (Get-Servidor) -ArgumentList $argumentos -PassThru -WindowStyle Hidden `
            -RedirectStandardOutput (Join-Path $raiz 'servidor.log') -RedirectStandardError (Join-Path $raiz 'servidor-erros.log')
        if (-not (Wait-Ate { Test-Path -LiteralPath $arquivoPorta } 20)) { throw 'O feed local não começou a responder.' }
        $base = "http://127.0.0.1:$((Get-Content -LiteralPath $arquivoPorta -Raw).Trim())"
    }
    $download = "$base/download/$tag"
    $release = [ordered]@{
        tag_name = $tag; name = "LocalCodePilot $versaoNova (teste)"; html_url = "$base/releases/$tag"
        draft = $false; prerelease = $true
        # Notas com frase de abertura em negrito só no cenário de sucesso: os demais conferem
        # o texto alternativo (T002 CA-2).
        body = $(if ($Nome -eq 'sucesso') { "# LocalCodePilot $versaoNova`n`n$resumoDoTeste Versão de teste.`n`n## Novidades`n`n- **Outro destaque.** Não vira resumo." } else { $null })
        assets = @(
            [ordered]@{ name = "LocalCodePilot-$versaoNova-windows-x64.zip"; browser_download_url = "$download/LocalCodePilot-$versaoNova-windows-x64.zip" },
            [ordered]@{ name = $nomeExe; browser_download_url = "$download/$nomeExe" },
            [ordered]@{ name = 'SHA256SUMS.txt'; browser_download_url = "$download/SHA256SUMS.txt" }
        )
    }
    [IO.File]::WriteAllText((Join-Path $feed.FullName 'releases.json'), (ConvertTo-Json @($release) -Depth 5 -Compress))

    # Instância de teste isolada.
    $ambienteOriginal = @{}
    foreach ($nomeVariavel in 'APPDATA', 'LOCALAPPDATA', 'TEMP', 'TMP', 'LOCALCODEPILOT_TEST_FEED', 'LOCALCODEPILOT_TEST_CLOSE_DELAY') {
        $ambienteOriginal[$nomeVariavel] = [Environment]::GetEnvironmentVariable($nomeVariavel)
    }
    $env:APPDATA = $appdata.FullName; $env:LOCALAPPDATA = $localappdata.FullName
    $env:TEMP = $temp.FullName; $env:TMP = $temp.FullName; $env:LOCALCODEPILOT_TEST_FEED = $base
    # O app demora 6 s a mais para fechar: a janela do atualizador passa a dizer que aguarda.
    $env:LOCALCODEPILOT_TEST_CLOSE_DELAY = $(if ($Nome -eq 'fechamento-lento') { '6' } else { $null })
    $vistosNoAtualizador = @{}
    $vistosNoAppAoFechar = @{}
    $atualizadorEncerrado = $false
    $app = $null
    $na_tela = ''
    $esperado = ''
    $tentarDeNovo = $false
    $atualizarAgora = $false
    $projetoRodando = $false
    $perguntaAntesDeBaixar = $false
    $perguntaSemProcessos = $false
    $listaComEstado = $false
    $focoNoAgoraNao = $false
    $agoraNaoManteve = $false
    $paginaOficial = $false
    $copiarErro = $false
    $novidadesNoAviso = $false
    $linhaDeNovidades = ''
    try {
        # Pasta de trabalho dentro do cenário: o que o app ou as ferramentas que ele consulta
        # gravarem na pasta atual (como um erl_crash.dump) não cai no repositório.
        $app = Start-Process -FilePath $alvo -WorkingDirectory $raiz -PassThru
        $botao = Wait-Ate { Find-Botao $app.Id 'Atualizar agora' } $(if ($Nome -eq 'sem-conexao') { 20 } else { 60 })
        if ($Nome -eq 'sem-conexao') {
            $esperado = '(nenhum aviso de atualização)'
            $na_tela = if ($botao) { 'Atualizar agora' } else { '' }
        }
        elseif (-not $botao) {
            $na_tela = (Get-TextosNaTela $app.Id) -join ' | '
            throw "O aviso de atualização não apareceu. Na tela: $na_tela"
        }
        else {
            $textosDoAviso = Get-TextosNaTela $app.Id
            $linhaDeNovidades = if ($Nome -eq 'sucesso') { "O que há de novo: $($resumoDoTeste.Trim('*'))" } else { 'Confira as novidades na página da versão.' }
            $novidadesNoAviso = $textosDoAviso -contains $linhaDeNovidades
            if ($Capturas -and $Nome -in 'sucesso', 'sha-errado') {
                New-Item -ItemType Directory -Force $Capturas | Out-Null
                Save-Janela $app.Id (Join-Path $Capturas "aviso-novidades-$Nome.png")
            }
            if ($dadosDoUsuario) {
                # A versão antiga abriu com os dados: sem eles, a comparação final não provaria nada.
                $faltando = @((Test-DadosDoUsuario $arquivoDeEstado $dadosDoUsuario).GetEnumerator() | Where-Object { -not $_.Value } | ForEach-Object { $_.Key -replace ' preservad[oa]$', '' })
                if ($faltando) { throw "Os dados preparados não estão gravados antes de atualizar: $($faltando -join ', ')." }
            }
            if ($Nome -eq 'processos-ativos') {
                # CA-5: com um projeto rodando, "Atualizar agora" pergunta antes de baixar.
                $projetoRodando = Start-ProjetoDeTeste $app.Id
                Invoke-Botao $botao
                $agoraNao = Wait-Ate { Find-Botao $app.Id 'Agora não' } 10
                $textosDaPergunta = Get-TextosNaTela $app.Id
                $perguntaAntesDeBaixar = [bool]$agoraNao -and ($textosDaPergunta -contains 'Há projetos em execução.') -and
                    ($textosDaPergunta -contains 'Atualizar e encerrar processos')
                $listaComEstado = ($textosDaPergunta -contains 'api-exemplo · dev') -and ($textosDaPergunta -contains 'Rodando')
                $focoNoAgoraNao = [bool]$agoraNao -and $agoraNao.Current.HasKeyboardFocus
                if ($Capturas) {
                    New-Item -ItemType Directory -Force $Capturas | Out-Null
                    Save-Janela $app.Id (Join-Path $Capturas 'confirmacao-processos-ativos.png')
                }
                if ($agoraNao) { Invoke-Botao $agoraNao }
                Start-Sleep -Seconds 3
                $agoraNaoManteve = (-not (Find-Botao $app.Id 'Agora não')) -and (@(Get-ProcessoDoProjeto).Count -gt 0) -and
                    -not ((Get-Content -LiteralPath (Join-Path $raiz 'servidor.log') -ErrorAction SilentlyContinue) -match [regex]::Escape($nomeExe))
                # Agora, sim: confirma e atualiza.
                Invoke-Botao (Wait-Ate { Find-Botao $app.Id 'Atualizar agora' } 10)
                $confirmar = Wait-Ate { Find-Botao $app.Id 'Atualizar e encerrar processos' } 10
                if (-not $confirmar) { throw "A confirmação não reapareceu. Na tela: $((Get-TextosNaTela $app.Id) -join ' | ')" }
                Invoke-Botao $confirmar
            }
            else {
                Invoke-Botao $botao
            }
            if ($Nome -eq 'processo-durante-download') {
                # Nada rodando no clique: baixa sem perguntar. Um projeto iniciado durante o
                # download não foi coberto por nenhuma escolha, então a pergunta vem no fim.
                $perguntaSemProcessos = [bool](Wait-Ate { Find-Botao $app.Id 'Agora não' } 2)
                $projetoRodando = Start-ProjetoDeTeste $app.Id
            }
            $esperado = switch ($Nome) {
                'sucesso' { "LocalCodePilot atualizado para a versão $versaoNova." }
                'processos-ativos' { "LocalCodePilot atualizado para a versão $versaoNova." }
                'processo-durante-download' { 'Há projetos em execução.' }
                'confirmacao-lenta' { "LocalCodePilot atualizado para a versão $versaoNova." }
                'fechamento-lento' { "LocalCodePilot atualizado para a versão $versaoNova." }
                'rollback' { "A versão $versaoAntiga foi restaurada e continua em uso" }
                # Falhas aparecem em camadas (T002.07): o título simples fica na tela e o erro
                # técnico fica recolhido em "Detalhes técnicos".
                'sha-errado' { 'Atualização recusada por segurança' }
                'queda-no-meio' { 'O download foi interrompido' }
                'assinatura-invalida' { 'Atualização recusada por segurança' }
            }
            $falhaNoDownload = $Nome -in 'sha-errado', 'queda-no-meio', 'assinatura-invalida'
            $naMesmaJanela = $falhaNoDownload -or $Nome -eq 'processo-durante-download'
            $na_tela = Wait-Ate {
                if (-not $naMesmaJanela) {
                    Watch-Atualizador $temp.FullName $vistosNoAtualizador "atualizador-$Nome" `
                        $(if ($Nome -eq 'confirmacao-lenta') { 'Reiniciando o LocalCodePilot...' } else { '' })
                    if (-not $app.HasExited) {
                        foreach ($texto in Get-TextosNaTela $app.Id) { $vistosNoAppAoFechar[$texto] = $true }
                    }
                }
                $processos = if ($naMesmaJanela) { @($app) } else {
                    @(Get-Process -ErrorAction SilentlyContinue | Where-Object { try { $_.Path -eq $alvo -and $_.Id -ne $app.Id } catch { $false } })
                }
                foreach ($processo in $processos) {
                    $texto = (Get-TextosNaTela $processo.Id) | Where-Object {
                        if ($naMesmaJanela) { $_ -eq $esperado } else { $_.Contains($esperado) }
                    } | Select-Object -First 1
                    if ($texto) { return $texto }
                }
            } 150
            if ($Nome -eq 'processo-durante-download' -and $na_tela) {
                $textosDaPergunta = Get-TextosNaTela $app.Id
                $listaComEstado = ($textosDaPergunta -contains 'api-exemplo · dev') -and ($textosDaPergunta -contains 'Rodando')
                if ($Capturas) {
                    New-Item -ItemType Directory -Force $Capturas | Out-Null
                    Save-Janela $app.Id (Join-Path $Capturas 'confirmacao-processo-durante-download.png')
                }
                Invoke-Botao (Find-Botao $app.Id 'Agora não')
                Start-Sleep -Seconds 3
                $agoraNaoManteve = (-not (Find-Botao $app.Id 'Agora não')) -and (@(Get-ProcessoDoProjeto).Count -gt 0)
            }
            if ($falhaNoDownload -and $na_tela) {
                $textosDaFalha = Get-TextosNaTela $app.Id
                $tentarDeNovo = $textosDaFalha -contains 'Tentar de novo'
                $atualizarAgora = [bool](Find-Botao $app.Id 'Atualizar agora')
                $paginaOficial = ($textosDaFalha -contains 'Consultar página oficial da versão') -or ($textosDaFalha -contains 'Ver página oficial da versão')
                $detalhes = Find-Botao $app.Id 'Detalhes técnicos'
                if ($detalhes) {
                    $padroes = $detalhes.GetSupportedPatterns() | ForEach-Object { $_.ProgrammaticName }
                    try {
                        if ($padroes -contains 'InvokePatternIdentifiers.Pattern') {
                            $detalhes.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
                        }
                        elseif ($padroes -contains 'TogglePatternIdentifiers.Pattern') {
                            $detalhes.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Toggle()
                        }
                        else { $detalhes.GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Expand() }
                    }
                    catch {}
                }
                $copiarErro = [bool](Wait-Ate { Find-Botao $app.Id 'Copiar erro técnico' } 5)
                if ($Capturas) {
                    New-Item -ItemType Directory -Force $Capturas | Out-Null
                    Save-Janela $app.Id (Join-Path $Capturas "atualizacao-$Nome.png")
                }
            }
        }
        # O atualizador (e a janela dele) e a limpeza terminam antes de conferir os arquivos.
        $atualizadorEncerrado = [bool](Wait-Ate {
            -not (Get-Process -ErrorAction SilentlyContinue | Where-Object { try { $_.Path -like "$($temp.FullName)\*" } catch { $false } })
        } 60)
        Start-Sleep -Seconds 3

        $atualizacoes = Join-Path $temp.FullName 'LocalCodePilot\updates'
        $shaFinal = (Get-FileHash -LiteralPath $alvo -Algorithm SHA256).Hash.ToLowerInvariant()
        $resultado = [ordered]@{
            cenario = $Nome
            na_tela = $(if ($na_tela) { $na_tela } elseif ($Nome -eq 'sem-conexao') { $esperado } else { '(texto esperado não apareceu)' })
            exe_final = $(if ($shaFinal -eq $shaNova) { $versaoNova } elseif ($shaFinal -eq $shaAntiga) { $versaoAntiga } else { 'outro' })
            sobras_na_instalacao = @(Get-ChildItem -LiteralPath $instalacao.FullName -File | Where-Object Name -ne 'LocalCodePilot.exe' | ForEach-Object Name) -join ', '
            registro_da_atualizacao = Test-Path -LiteralPath (Join-Path $configuracoes.FullName 'update-state.json')
            copia_das_configuracoes = @(Get-ChildItem -LiteralPath (Join-Path $configuracoes.FullName 'backups') -Directory -ErrorAction SilentlyContinue | ForEach-Object Name) -join ', '
            preparos_em_temp = @(Get-ChildItem -LiteralPath $atualizacoes -Directory -ErrorAction SilentlyContinue).Count
            downloads_parciais = @(Get-ChildItem -LiteralPath $atualizacoes -Recurse -File -Filter '*.part' -ErrorAction SilentlyContinue).Count
            app_aberto = [bool](Get-Process -ErrorAction SilentlyContinue | Where-Object { try { $_.Path -eq $alvo } catch { $false } })
        }

        $exeEsperado = if ($Nome -in 'sucesso', 'confirmacao-lenta', 'fechamento-lento', 'processos-ativos') { $versaoNova } else { $versaoAntiga }
        $checagens = [ordered]@{
            'texto esperado na tela' = [bool]$na_tela
            "executável final é $exeEsperado" = $resultado.exe_final -eq $exeEsperado
            'nenhuma sobra ao lado do executável' = -not $resultado.sobras_na_instalacao
            'registro da atualização removido' = -not $resultado.registro_da_atualizacao
            'nenhum download parcial' = $resultado.downloads_parciais -eq 0
            'app aberto no fim' = $resultado.app_aberto
        }
        if ($Nome -eq 'sem-conexao') { $checagens['texto esperado na tela'] = -not $na_tela }
        if ($Nome -eq 'processos-ativos') {
            $checagens['projeto rodando antes de atualizar'] = [bool]$projetoRodando
            $checagens['pergunta antes de baixar (aviso e botões aprovados)'] = $perguntaAntesDeBaixar
            $checagens['lista o projeto com o estado'] = $listaComEstado
            $checagens['foco inicial em Agora não'] = $focoNoAgoraNao
            $checagens['Agora não: nada baixado e o projeto continua rodando'] = $agoraNaoManteve
            $checagens['processo do projeto encerrado depois de atualizar'] = @(Get-ProcessoDoProjeto).Count -eq 0
            $checagens['pasta de preparo removida'] = $resultado.preparos_em_temp -eq 0
        }
        if ($Nome -eq 'processo-durante-download') {
            $checagens['sem pergunta no clique (nada rodando)'] = -not $perguntaSemProcessos
            $checagens['projeto iniciado durante o download'] = [bool]$projetoRodando
            $checagens['lista o projeto com o estado'] = $listaComEstado
            $checagens['Agora não: nada instalado e o projeto continua rodando'] = $agoraNaoManteve
            $checagens['arquivo preparado descartado'] = $resultado.preparos_em_temp -eq 0
        }
        if ($Nome -in 'sucesso', 'confirmacao-lenta', 'fechamento-lento') {
            $checagens["cópia das configurações em backups\antes-de-$versaoNova"] = $resultado.copia_das_configuracoes -eq "antes-de-$versaoNova"
            $checagens['pasta de preparo removida'] = $resultado.preparos_em_temp -eq 0
        }
        if ($Nome -in 'sucesso', 'confirmacao-lenta', 'fechamento-lento', 'rollback', 'processos-ativos') {
            # T002.11: a janela do atualizador cobre o intervalo com o app fechado e some sozinha.
            $resultado.janela_do_atualizador = @($vistosNoAtualizador.Keys | Where-Object { $_ -notlike 'captura:*' -and $_ -notlike 'fechada:*' } | Sort-Object) -join ' | '
            $checagens["janela do atualizador com o título '$tituloDoAtualizador'"] = $vistosNoAtualizador.ContainsKey("titulo:$tituloDoAtualizador")
            $checagens['janela do atualizador explica que pode ser fechada'] = $vistosNoAtualizador.ContainsKey($avisoDoAtualizador)
            $checagens['janela do atualizador mostra Instalando ou Reiniciando'] = $vistosNoAtualizador.ContainsKey('Instalando a atualização...') -or
                $vistosNoAtualizador.ContainsKey('Reiniciando o LocalCodePilot...')
            $checagens['janela do atualizador nunca mostra o resultado'] = -not ($vistosNoAtualizador.Keys | Where-Object { $_ -like 'LocalCodePilot atualizado*' -or $_ -like '*foi restaurada*' })
            $checagens['atualizador e janela encerrados sozinhos'] = $atualizadorEncerrado
        }
        if ($dadosDoUsuario) {
            # T049: a versão que ficou aberta (nova no sucesso, anterior no rollback) manteve os dados.
            foreach ($item in (Test-DadosDoUsuario $arquivoDeEstado $dadosDoUsuario).GetEnumerator()) {
                $checagens[$item.Key] = $item.Value
            }
        }
        if ($Nome -eq 'confirmacao-lenta') {
            # O X só esconde a janela: o atualizador continua e a versão nova confirma sozinha.
            $checagens['janela do atualizador fechada pelo X durante Reiniciando'] = $vistosNoAtualizador.ContainsKey('fechada:janela')
            $resultado.depois_do_x = $vistosNoAtualizador['fechada:diagnostico']
            $checagens['atualizador continuou depois do X'] = $vistosNoAtualizador['fechada:atualizador continuou sem janela'] -eq $true
        }
        if ($Nome -eq 'fechamento-lento') {
            $resultado.app_ao_fechar = @($vistosNoAppAoFechar.Keys | Sort-Object) -join ' | '
            $checagens["app mostra 'Instalando a atualização...' antes de fechar"] = $vistosNoAppAoFechar.ContainsKey('Instalando a atualização...')
            $checagens["janela do atualizador mostra 'Aguardando o LocalCodePilot fechar...'"] = $vistosNoAtualizador.ContainsKey('Aguardando o LocalCodePilot fechar...')
            $checagens['janela do atualizador mostra Reiniciando depois de aguardar'] = $vistosNoAtualizador.ContainsKey('Reiniciando o LocalCodePilot...')
        }
        if ($Nome -in 'sha-errado', 'queda-no-meio', 'assinatura-invalida') {
            $checagens['pasta de preparo removida'] = $resultado.preparos_em_temp -eq 0
            $checagens['link para a página oficial da versão'] = $paginaOficial
            $checagens['Detalhes técnicos com Copiar erro técnico'] = $copiarErro
            # Recusa por segurança não oferece "Tentar de novo" nem "Atualizar agora"; queda no download oferece.
            if ($Nome -eq 'queda-no-meio') { $checagens['oferece Tentar de novo'] = $tentarDeNovo }
            else { $checagens['sem Tentar de novo nem Atualizar agora na recusa por segurança'] = -not ($tentarDeNovo -or $atualizarAgora) }
        }
        if ($Nome -in 'sucesso', 'sha-errado') {
            # Com notas: o resumo; sem notas: o texto alternativo (T002 CA-2).
            $checagens["aviso mostra '$linhaDeNovidades'"] = $novidadesNoAviso
        }
        if ($Nome -eq 'assinatura-invalida') {
            $checagens['executável nem chegou a ser baixado'] = -not ((Get-Content -LiteralPath (Join-Path $raiz 'servidor.log') -ErrorAction SilentlyContinue) -match [regex]::Escape($nomeExe))
        }
        $resultado.checagens = $checagens
        $resultado.aprovado = -not ($checagens.Values -contains $false)
        [pscustomobject]$resultado
    }
    finally {
        Stop-ProcessosDaPasta
        Get-ProcessoDoProjeto | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
        foreach ($nomeVariavel in $ambienteOriginal.Keys) {
            [Environment]::SetEnvironmentVariable($nomeVariavel, $ambienteOriginal[$nomeVariavel])
        }
    }
}

# --- Cenários do instalador (Inno Setup) -------------------------------------

$iscc = @(
    (Get-Command ISCC.exe -ErrorAction SilentlyContinue | Select-Object -First 1 -ExpandProperty Source),
    (Join-Path $env:LOCALAPPDATA 'Programs\Inno Setup 6\ISCC.exe'),
    (Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6\ISCC.exe'),
    (Join-Path $env:ProgramFiles 'Inno Setup 6\ISCC.exe')
) | Where-Object { $_ -and (Test-Path -LiteralPath $_ -PathType Leaf) } | Select-Object -First 1
# Só a entrada do AppId de teste; a da instalação real nunca é lida nem tocada.
$chaveDoTesteNoRegistro = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\$($appIdDoTeste)_is1"
$arquivosDoInstalador = @('LocalCodePilot.exe', 'LICENSE', 'README-WINDOWS.txt', 'RELEASE-NOTES.md', 'unins000.exe', 'unins000.dat')

# Gera um instalador de teste com o script oficial, outro AppId, outro nome e sem atalhos.
# -Falhar: o instalador recusa instalar no "Preparando para instalar" (como um bloqueio).
function Get-Instalador([string]$Nome, [string]$Executavel, [string]$Versao, [switch]$Falhar) {
    if (-not $iscc) { throw 'O Inno Setup 6 (ISCC.exe) não foi encontrado: winget install JRSoftware.InnoSetup.' }
    $saida = New-Item -ItemType Directory -Force (Join-Path $binarios 'instaladores')
    $conteudo = New-Item -ItemType Directory -Force (Join-Path $saida.FullName "$Nome-conteudo")
    Copy-Item -LiteralPath $Executavel -Destination (Join-Path $conteudo.FullName 'LocalCodePilot.exe') -Force
    Copy-Item -LiteralPath (Join-Path $repositorio 'LICENSE') -Destination $conteudo.FullName -Force
    Set-Content -LiteralPath (Join-Path $conteudo.FullName 'README-WINDOWS.txt') -Value 'teste' -Encoding ascii
    Set-Content -LiteralPath (Join-Path $conteudo.FullName 'RELEASE-NOTES.md') -Value "# $Versao (teste)" -Encoding ascii
    $script = Join-Path $repositorio 'packaging\windows\LocalCodePilot.iss'
    if ($Falhar) {
        $oficial = $script
        $script = Join-Path $saida.FullName "$Nome.iss"
        Set-Content -LiteralPath $script -Encoding UTF8 -Value @(
            "#include `"$oficial`"",
            '[Code]',
            'function PrepareToInstall(var NeedsRestart: Boolean): String;',
            'begin',
            "  Result := 'falha simulada pelo teste de atualização';",
            'end;'
        )
    }
    $preferencia = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        & $iscc /Qp "/DAppVersion=$Versao" "/DSourceDir=$($conteudo.FullName)" "/DRepositoryRoot=$repositorio" `
            "/DOutputDir=$($saida.FullName)" "/DOutputBaseFilename=$Nome" "/DAppIdValue={$appIdDoTeste" `
            '/DAppDisplayName=LocalCodePilot E2E (teste)' '/DSemAtalhos' $script | Out-Null
        if ($LASTEXITCODE -ne 0) { throw "O Inno Setup falhou com código $LASTEXITCODE ao gerar $Nome." }
    }
    finally { $ErrorActionPreference = $preferencia }
    Join-Path $saida.FullName "$Nome.exe"
}

# Desinstala a cópia de teste (só se estiver dentro da pasta do teste) e remove a entrada dela.
function Remove-InstalacaoDeTeste {
    $chave = Get-ItemProperty -LiteralPath $chaveDoTesteNoRegistro -ErrorAction SilentlyContinue
    if (-not $chave) { return }
    $local = [string]$chave.InstallLocation
    $desinstalador = if ($local) { Join-Path $local 'unins000.exe' } else { '' }
    if ($local -and (Test-DentroDaPasta $local) -and (Test-Path -LiteralPath $desinstalador)) {
        Start-Process -FilePath $desinstalador -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART' -Wait
        Wait-Ate { -not (Test-Path -LiteralPath $chaveDoTesteNoRegistro) } 30 | Out-Null
    }
    if (Test-Path -LiteralPath $chaveDoTesteNoRegistro) { Remove-Item -LiteralPath $chaveDoTesteNoRegistro -Recurse -Force }
}

# O texto inteiro está dentro da janela (não só na árvore de acessibilidade): o retângulo do
# rótulo cabe no retângulo da janela.
function Test-TextoDentroDaJanela([int]$ProcessId, [string]$Texto) {
    $janela = Get-Janela $ProcessId
    if (-not $janela) { return $false }
    $condicao = New-Object System.Windows.Automation.PropertyCondition($uia::NameProperty, $Texto)
    $rotulo = $janela.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $condicao)
    if (-not $rotulo) { return $false }
    $r = $rotulo.Current.BoundingRectangle; $j = $janela.Current.BoundingRectangle
    ($r.Width -gt 0) -and ($r.Left -ge $j.Left) -and ($r.Right -le $j.Right) -and ($r.Top -ge $j.Top) -and ($r.Bottom -le $j.Bottom)
}

function Get-VersaoRegistrada {
    $chave = Get-ItemProperty -LiteralPath $chaveDoTesteNoRegistro -ErrorAction SilentlyContinue
    if ($chave -and $chave.PSObject.Properties['DisplayVersion']) { [string]$chave.DisplayVersion } else { '' }
}

function Invoke-CenarioInstalador([string]$Nome) {
    Stop-ProcessosDaPasta
    Remove-InstalacaoDeTeste
    $raiz = Join-Path $Pasta $Nome
    if (Test-Path -LiteralPath $raiz) { Remove-Item -LiteralPath $raiz -Recurse -Force }
    # Pasta com espaço: o atualizador passa /DIR entre aspas ao instalador.
    $instalacao = Join-Path $raiz 'instalacao com espaco'
    $appdata = New-Item -ItemType Directory -Force (Join-Path $raiz 'appdata')
    $localappdata = New-Item -ItemType Directory -Force (Join-Path $raiz 'localappdata')
    $temp = New-Item -ItemType Directory -Force (Join-Path $raiz 'temp')
    $projetos = New-Item -ItemType Directory -Force (Join-Path $raiz 'projetos-vazios')
    $configuracoes = New-Item -ItemType Directory -Force (Join-Path $appdata 'LocalCodePilot')
    Set-Content -LiteralPath (Join-Path $configuracoes 'scan-roots.txt') -Value $projetos.FullName -Encoding ascii

    $antiga = Get-Variante 'antiga' $versaoAntiga ''
    $inicioDaNova = if ($Nome -eq 'instalador-nao-abriu') { 'fail' } else { '' }
    $nova = Get-Variante "nova$(if ($inicioDaNova) { "-$inicioDaNova" })" $versaoNova $inicioDaNova
    $setupAntigo = Get-Instalador 'setup-antigo' $antiga $versaoAntiga
    $sufixo = switch ($Nome) { 'instalador-falha' { '-falha' } 'instalador-nao-abriu' { '-nao-abre' } default { '' } }
    $setupNovo = Get-Instalador "setup-novo$sufixo" $nova $versaoNova -Falhar:($Nome -eq 'instalador-falha')
    $shaAntiga = (Get-FileHash -LiteralPath $antiga -Algorithm SHA256).Hash.ToLowerInvariant()
    $shaNova = (Get-FileHash -LiteralPath $nova -Algorithm SHA256).Hash.ToLowerInvariant()

    $servidor = $null
    $app = $null
    $ambienteOriginal = @{}
    foreach ($nomeVariavel in 'APPDATA', 'LOCALAPPDATA', 'TEMP', 'TMP', 'LOCALCODEPILOT_TEST_FEED') {
        $ambienteOriginal[$nomeVariavel] = [Environment]::GetEnvironmentVariable($nomeVariavel)
    }
    try {
        # A versão antiga instalada pelo instalador, como na máquina de quem baixou o setup.
        $instalouAntiga = Start-Process -FilePath $setupAntigo -PassThru -Wait -ArgumentList @(
            '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/SP-', "`"/DIR=$instalacao`"", "`"/LOG=$(Join-Path $raiz 'instalacao-antiga.log')`"")
        if ($instalouAntiga.ExitCode -ne 0) { throw "O instalador antigo falhou com código $($instalouAntiga.ExitCode)." }
        $alvo = Join-Path $instalacao 'LocalCodePilot.exe'
        if ((Get-VersaoRegistrada) -ne $versaoAntiga) { throw 'A instalação antiga não registrou a versão esperada.' }

        # Feed local com o executável, o instalador novo e os checksums dos dois.
        $feed = New-Item -ItemType Directory -Force (Join-Path $raiz 'feed')
        $tag = "v$versaoNova"
        $assets = New-Item -ItemType Directory -Force (Join-Path $feed.FullName "download\$tag")
        $nomeExe = "LocalCodePilot-$versaoNova-windows-x64.exe"
        $nomeSetup = "LocalCodePilotSetup-$versaoNova-windows-x64.exe"
        Copy-Item -LiteralPath $nova -Destination (Join-Path $assets.FullName $nomeExe)
        Copy-Item -LiteralPath $setupNovo -Destination (Join-Path $assets.FullName $nomeSetup)
        $shaSetup = (Get-FileHash -LiteralPath $setupNovo -Algorithm SHA256).Hash.ToLowerInvariant()
        $checksums = Join-Path $assets.FullName 'SHA256SUMS.txt'
        Set-Content -LiteralPath $checksums -Value @("$shaNova  $nomeExe", "$shaSetup  $nomeSetup") -Encoding ascii
        Set-Assinatura $checksums $chaveDoTeste.Privada
        $arquivoPorta = Join-Path $raiz 'porta.txt'
        $servidor = Start-Process -FilePath (Get-Servidor) -PassThru -WindowStyle Hidden `
            -ArgumentList @('--dir', "`"$($feed.FullName)`"", '--port', '0', '--port-file', "`"$arquivoPorta`"") `
            -RedirectStandardOutput (Join-Path $raiz 'servidor.log') -RedirectStandardError (Join-Path $raiz 'servidor-erros.log')
        if (-not (Wait-Ate { Test-Path -LiteralPath $arquivoPorta } 20)) { throw 'O feed local não começou a responder.' }
        $base = "http://127.0.0.1:$((Get-Content -LiteralPath $arquivoPorta -Raw).Trim())"
        $download = "$base/download/$tag"
        $release = [ordered]@{
            tag_name = $tag; name = "LocalCodePilot $versaoNova (teste)"; html_url = "$base/releases/$tag"
            draft = $false; prerelease = $true; body = $null
            assets = @(
                [ordered]@{ name = "LocalCodePilot-$versaoNova-windows-x64.zip"; browser_download_url = "$download/LocalCodePilot-$versaoNova-windows-x64.zip" },
                [ordered]@{ name = $nomeSetup; browser_download_url = "$download/$nomeSetup" },
                [ordered]@{ name = $nomeExe; browser_download_url = "$download/$nomeExe" },
                [ordered]@{ name = 'SHA256SUMS.txt'; browser_download_url = "$download/SHA256SUMS.txt" }
            )
        }
        [IO.File]::WriteAllText((Join-Path $feed.FullName 'releases.json'), (ConvertTo-Json @($release) -Depth 5 -Compress))

        $env:APPDATA = $appdata.FullName; $env:LOCALAPPDATA = $localappdata.FullName
        $env:TEMP = $temp.FullName; $env:TMP = $temp.FullName; $env:LOCALCODEPILOT_TEST_FEED = $base
        $app = Start-Process -FilePath $alvo -WorkingDirectory $raiz -PassThru
        $botao = Wait-Ate { Find-Botao $app.Id 'Atualizar agora' } 60
        if (-not $botao) { throw "O aviso de atualização não apareceu. Na tela: $((Get-TextosNaTela $app.Id) -join ' | ')" }
        Invoke-Botao $botao

        $esperado = switch ($Nome) {
            'instalador-sucesso' { "LocalCodePilot atualizado para a versão $versaoNova." }
            'instalador-falha' { 'A instalação não foi concluída' }
            'instalador-nao-abriu' { "A versão $versaoNova não abriu. Restauramos o aplicativo e as configurações da versão $versaoAntiga; você pode continuar trabalhando. A lista de programas do Windows ainda pode mostrar a versão $versaoNova. Tente novamente mais tarde ou baixe o instalador na página oficial." }
        }
        $reaberto = $null
        $vistosNoAtualizador = @{}
        $na_tela = Wait-Ate {
            Watch-Atualizador $temp.FullName $vistosNoAtualizador "atualizador-$Nome"
            foreach ($processo in @(Get-Process -ErrorAction SilentlyContinue | Where-Object { try { $_.Path -eq $alvo -and $_.Id -ne $app.Id } catch { $false } })) {
                $texto = (Get-TextosNaTela $processo.Id) | Where-Object {
                    if ($Nome -eq 'instalador-falha') { $_ -eq $esperado } else { $_.Contains($esperado) }
                } | Select-Object -First 1
                if ($texto) { $script:reabertoId = $processo.Id; return $texto }
            }
        } 180
        if ($na_tela) { $reaberto = $script:reabertoId }
        $avisoInteiro = [bool]$reaberto -and (Test-TextoDentroDaJanela $reaberto $(if ($Nome -eq 'instalador-falha') { "$esperado. Não foi possível instalar a versão $versaoNova. A versão $versaoAntiga foi reaberta e você pode continuar trabalhando. Tente novamente mais tarde ou baixe o instalador na página oficial." } else { $na_tela }))

        $mensagemAprovada = $false; $tentarDeNovo = $false; $paginaOficial = $false; $copiarErro = $false; $codigoNoDetalhe = $false
        if ($Nome -eq 'instalador-falha' -and $reaberto) {
            $textos = Get-TextosNaTela $reaberto
            $mensagemAprovada = $textos -contains "Não foi possível instalar a versão $versaoNova. A versão $versaoAntiga foi reaberta e você pode continuar trabalhando. Tente novamente mais tarde ou baixe o instalador na página oficial."
            $tentarDeNovo = $textos -contains 'Tentar de novo'
            $paginaOficial = $textos -contains 'Ver página oficial da versão'
            $detalhes = Find-Botao $reaberto 'Detalhes técnicos'
            if ($detalhes) { try { Invoke-Botao $detalhes } catch {} }
            $copiarErro = [bool](Wait-Ate { Find-Botao $reaberto 'Copiar erro técnico' } 5)
            $codigoNoDetalhe = [bool]((Get-TextosNaTela $reaberto) | Where-Object { $_ -like 'o instalador terminou com o código *registro do instalador:*update-setup.log' })
        }
        if ($Capturas -and $reaberto) {
            New-Item -ItemType Directory -Force $Capturas | Out-Null
            Save-Janela $reaberto (Join-Path $Capturas "atualizacao-$Nome.png")
        }

        $atualizadorEncerrado = [bool](Wait-Ate {
            -not (Get-Process -ErrorAction SilentlyContinue | Where-Object { try { $_.Path -like "$($temp.FullName)\*" } catch { $false } })
        } 60)
        Start-Sleep -Seconds 3

        $atualizacoes = Join-Path $temp.FullName 'LocalCodePilot\updates'
        $shaFinal = (Get-FileHash -LiteralPath $alvo -Algorithm SHA256).Hash.ToLowerInvariant()
        $resultado = [ordered]@{
            cenario = $Nome
            na_tela = $(if ($na_tela) { $na_tela } else { '(texto esperado não apareceu)' })
            janela_do_atualizador = @($vistosNoAtualizador.Keys | Where-Object { $_ -notlike 'captura:*' } | Sort-Object) -join ' | '
            exe_final = $(if ($shaFinal -eq $shaNova) { $versaoNova } elseif ($shaFinal -eq $shaAntiga) { $versaoAntiga } else { 'outro' })
            versao_na_lista_de_programas = Get-VersaoRegistrada
            sobras_na_instalacao = @(Get-ChildItem -LiteralPath $instalacao -File | Where-Object { $_.Name -notin $arquivosDoInstalador } | ForEach-Object Name) -join ', '
            desinstalador = Test-Path -LiteralPath (Join-Path $instalacao 'unins000.exe')
            registro_da_atualizacao = Test-Path -LiteralPath (Join-Path $configuracoes.FullName 'update-state.json')
            preparos_em_temp = @(Get-ChildItem -LiteralPath $atualizacoes -Directory -ErrorAction SilentlyContinue).Count
            app_aberto = [bool](Get-Process -ErrorAction SilentlyContinue | Where-Object { try { $_.Path -eq $alvo } catch { $false } })
        }
        $exeEsperado = if ($Nome -eq 'instalador-sucesso') { $versaoNova } else { $versaoAntiga }
        # Quando a versão nova não abre, só o executável volta: a lista de programas continua na nova (texto aprovado).
        $listaEsperada = if ($Nome -eq 'instalador-falha') { $versaoAntiga } else { $versaoNova }
        $checagens = [ordered]@{
            'texto esperado na tela' = [bool]$na_tela
            "executável final é $exeEsperado" = $resultado.exe_final -eq $exeEsperado
            "lista de programas mostra $listaEsperada" = $resultado.versao_na_lista_de_programas -eq $listaEsperada
            'desinstalador continua na pasta' = $resultado.desinstalador
            'nenhuma sobra ao lado do executável' = -not $resultado.sobras_na_instalacao
            'registro da atualização removido' = -not $resultado.registro_da_atualizacao
            'app aberto no fim' = $resultado.app_aberto
            'aviso ao reabrir inteiro dentro da janela' = $avisoInteiro
            # T002.11: a janela do atualizador acompanha o instalador e nunca mostra o resultado.
            "janela do atualizador com o título '$tituloDoAtualizador'" = $vistosNoAtualizador.ContainsKey("titulo:$tituloDoAtualizador")
            "janela do atualizador mostra 'Instalando a atualização...'" = $vistosNoAtualizador.ContainsKey('Instalando a atualização...')
            'janela do atualizador explica que pode ser fechada' = $vistosNoAtualizador.ContainsKey($avisoDoAtualizador)
            'janela do atualizador nunca mostra o resultado' = -not ($vistosNoAtualizador.Keys | Where-Object { $_ -like 'LocalCodePilot atualizado*' -or $_ -like '*não foi concluída*' -or $_ -like '*não abriu*' })
            'atualizador e janela encerrados sozinhos' = $atualizadorEncerrado
        }
        if ($Nome -eq 'instalador-sucesso') {
            $checagens['instalador novo baixado (não o executável)'] = (Get-Content -LiteralPath (Join-Path $raiz 'servidor.log') -ErrorAction SilentlyContinue) -match [regex]::Escape($nomeSetup)
            $checagens['pasta de preparo removida'] = $resultado.preparos_em_temp -eq 0
        }
        if ($Nome -eq 'instalador-falha') {
            $checagens['mensagem aprovada'] = $mensagemAprovada
            $checagens['oferece Tentar de novo'] = $tentarDeNovo
            $checagens['link para a página oficial da versão'] = $paginaOficial
            $checagens['Detalhes técnicos com Copiar erro técnico'] = $copiarErro
            $checagens['código de saída e registro do instalador nos detalhes'] = $codigoNoDetalhe
            $checagens['registro do instalador guardado com as configurações'] = Test-Path -LiteralPath (Join-Path $configuracoes.FullName 'update-setup.log')
        }
        $resultado.checagens = $checagens
        $resultado.aprovado = -not ($checagens.Values -contains $false)
        [pscustomobject]$resultado
    }
    finally {
        Stop-ProcessosDaPasta
        if ($servidor) { Stop-Process -Id $servidor.Id -Force -ErrorAction SilentlyContinue }
        foreach ($nomeVariavel in $ambienteOriginal.Keys) {
            [Environment]::SetEnvironmentVariable($nomeVariavel, $ambienteOriginal[$nomeVariavel])
        }
        Remove-InstalacaoDeTeste
    }
}

# --- Execução ----------------------------------------------------------------

$resultados = @()
foreach ($nome in $Cenario) {
    Write-Host ''
    Write-Host "=== Cenário: $nome ==="
    try {
        $resultado = Invoke-Cenario $nome
    }
    catch {
        $resultado = [pscustomobject]@{ cenario = $nome; aprovado = $false; erro = $_.Exception.Message }
    }
    $resultados += $resultado
    $resultado | Format-List | Out-String | Write-Host
    if ($resultado.PSObject.Properties['checagens']) {
        foreach ($item in $resultado.checagens.GetEnumerator()) {
            Write-Host ("  [{0}] {1}" -f $(if ($item.Value) { 'ok' } else { 'FALHOU' }), $item.Key)
        }
    }
}

Write-Host ''
Write-Host '=== Resumo ==='
foreach ($resultado in $resultados) {
    Write-Host ("  {0,-18} {1}" -f $resultado.cenario, $(if ($resultado.aprovado) { 'aprovado' } else { 'FALHOU' }))
}
Write-Host "Pasta do teste: $Pasta"
if ($resultados | Where-Object { -not $_.aprovado }) { exit 1 }
