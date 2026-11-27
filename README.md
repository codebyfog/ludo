# Ludo 0.3

Launcher independente para Minecraft Java no Linux x86_64. A interface usa Rust, GTK4 e libadwaita. O Ludo cria, instala e executa instâncias modernas vanilla e Fabric usando Java. O formato de instâncias é compatível com arquivos do Prism Launcher. Todo o fluxo desta edição roda sem o executável do Prism.

## Executar no Arch Linux

Após extrair o ZIP, execute no diretório que contém a pasta Ludo:

```sh
sudo pacman -S --needed gtk4 libadwaita curl jre21-openjdk pandoc-cli
cd Ludo
./bin/ludo-launcher
```

O Ludo usa o Pandoc local para interpretar as descrições Markdown e HTML dos autores. A apresentação é feita com widgets GTK. Quando o conversor está ausente, o aplicativo mostra o texto de origem. Imagens são baixadas sob demanda e armazenadas em `~/.cache/ludo/catalog-images/`.

## Encontrar mods e modpacks

| Tarefa | Onde abrir |
| --- | --- |
| Procurar um modpack | Lupa da biblioteca ou **Menu → Explorar modpacks** (Ctrl+E) |
| Adicionar mods a uma instância Fabric | **Instância → Mods → Explorar mods** |
| Instalar um arquivo já baixado | **Menu → Importar modpack local** ou **Instância → Mods → Adicionar mod** |

O seletor de fonte alterna entre Modrinth e CurseForge. No catálogo por API, digite um termo, abra um resultado para ler a página do projeto, veja a galeria, escolha a versão e clique em **Instalar**. A busca de mods usa a versão do Minecraft e o carregador da instância quando disponíveis. Os botões de paginação percorrem mais resultados.

- **Modrinth** oferece busca e instalação por API sem chave. O Ludo instala JARs e modpacks vanilla/Fabric e verifica os hashes dos downloads.
- **CurseForge** oferece busca e instalação por API nas distribuições com chave. A credencial pertence ao projeto e pode ser fornecida pelo mantenedor ao compilar. Esta edição vem sem a chave e sinaliza a indisponibilidade no próprio catálogo. Com a credencial, o CurseForge usa as mesmas páginas GTK de resultados, descrição, imagens e seleção de versão do Modrinth. Modpacks ZIP que referenciam arquivos hospedados no CurseForge precisam da API para resolver esses arquivos. A instalação respeita as restrições de distribuição de cada projeto.
- Ao instalar um **mod avulso**, consulte a página do projeto e instale suas dependências obrigatórias na mesma instância. Para **modpacks**, os arquivos obrigatórios compatíveis listados no manifesto são instalados juntos. Pacotes que exigem outro carregador são rejeitados antes de aparecer na biblioteca.
- O importador CurseForge aceita manifestos de Minecraft, mods JAR e arquivos de configuração em overrides. O importador Modrinth aceita arquivos obrigatórios do cliente no CDN do Modrinth e aplica overrides e client-overrides.

## Jogar e entrar com Microsoft

Crie uma instância, selecione a versão de Minecraft e escolha vanilla ou Fabric. O exemplo padrão usa Minecraft 1.21.1 e Java 21. Ajuste o executável e a memória nas preferências. Com múltiplos JREs no Arch, um caminho típico é `/usr/lib/jvm/java-21-openjdk/bin/java`.

**Entrar com Microsoft** e **Jogar** iniciam o fluxo de código de dispositivo usando o ID público do Ludo incluído no executável. Abra o endereço indicado e digite o código exibido. O acesso ao jogo depende da configuração do aplicativo no Microsoft Entra, da autorização para os serviços do Minecraft e de um perfil com acesso ao Minecraft Java. **Jogar demonstração** continua disponível sem autenticação.

## Configuração do distribuidor

O mantenedor pode fornecer o ID público autorizado em `LUDO_CLIENT_ID` ao compilar ou iniciar o Ludo. O login implementa o fluxo de dispositivo Microsoft, autenticação no Xbox e obtenção do perfil Minecraft. A sessão permanece em memória. O campo de ID nas preferências foi removido. Configurações previamente salvas continuam válidas.

Para usar a API do CurseForge, configure `LUDO_CURSEFORGE_API_KEY` em tempo de execução ou prepare uma distribuição autorizada pelo provedor. Uma chave incorporada a um executável desktop pode ser extraída. Guarde a chave fora do repositório.

## Dados, compilação e verificação

O Ludo respeita os diretórios XDG. Por padrão, instâncias e mundos ficam em `~/.local/share/ludo/instances/`, downloads compartilhados em `~/.cache/ludo/`, preferências em `~/.config/ludo/settings.ini` e a saída da última execução em `ludo-game.log` dentro da instância.

Para compilar, instale Rust estável, Cargo, compilador C, pkg-config, GTK 4.8+ e libadwaita 1.5+.

```sh
cargo test --locked
cargo run --release --locked
```

Nove testes verificam o gerenciamento de instâncias, regras de lançamento, execução com cache de teste, Maven, mods, importação Modrinth, filtros de catálogo e importação CurseForge e equivalência entre descrições em Markdown e HTML. O teste gráfico usou serviços simulados para abrir os catálogos, escolher uma versão e instalar um modpack. O teste da página de projeto carregou imagens e descrições simuladas dos dois serviços com títulos contendo &. Os serviços públicos e uma conta Microsoft real não foram validados nesta máquina. O executável incluído foi compilado com rustc e bibliotecas Rust pré-compiladas.

A execução abrange as versões modernas com argumentos estruturados e bibliotecas nativas no classpath. Forge, NeoForge, Quilt e versões antigas com nativos separados ainda estão fora da cobertura. Instâncias externas compatíveis usam as preferências Java do Ludo.

Projeto de referência para o formato e os fluxos: [Prism Launcher](https://github.com/PrismLauncher/PrismLauncher). Licença GPL-3.0-only.
