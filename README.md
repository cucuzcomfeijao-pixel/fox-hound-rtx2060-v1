FoxHound 2060 — TESTE 6GB VRAM
Versão experimental do FoxHound para testes em placas de vídeo com 6 GB de VRAM.
Como executar (Windows 10 e 11)

1. Abra o arquivo victory.toml.
2. Altere o caminho de game_dir para a pasta onde está sua build do GTA 6 (a pasta que contém game_scarlett_master.exe). Exemplo:
   game_dir = 'D:\Jogos\GTA6'
3. Salve o arquivo.
4. Execute Play-VIctory-6GB.cmd.

Atenção: o launcher também pode usar a variável VICTORY_GAME_DIR. Se ele indicar que não encontrou game_scarlett_master.exe, configure VICTORY_GAME_DIR com o mesmo caminho informado no victory.toml, ou coloque o jogo na pasta game esperada pelo launcher. O caminho do exemplo é ilustrativo.
Compilar (opcional)
Se a pasta já contém o executável do FoxHound, não precisa compilar.

Caso queira compilar o projeto no Windows 10 ou 11, instale o Rust e os Visual Studio Build Tools com o componente Desenvolvimento para desktop com C++. No terminal de desenvolvedor do Visual Studio, dentro da pasta do projeto, execute:
cargo build --release --locked -p victory
O executável gerado fica em target\release\victory.exe. O launcher pode dar preferência a victory-3d-rtx-pareto-residency.exe na pasta principal, caso esse arquivo exista.

Se aparecer um erro relacionado a DirectX ou DLLs, confira primeiro os arquivos e dependências que já acompanham o pacote antes de instalar algo adicional.
Sobre a V4
A V4 inclui alterações experimentais no gerenciamento de memória, staging, streaming e carregamento de recursos. Durante testes anteriores foram registrados erros de memória como 0x8007000E e E_OUTOFMEMORY.

O perfil de 6 GB utiliza configurações de DirectStorage voltadas aos testes, mas não garante consumo máximo de 6 GB de VRAM, nem elimina todos os travamentos. O desempenho ainda está em desenvolvimento.