# Axios Temp

Temperatura da CPU e da GPU em um app só, para Windows. Feito em Rust com egui.

- Temperatura atual, mínima e máxima de cada uma, com gráfico dos últimos 10 minutos
- Dois números na bandeja: verde = boa, amarelo = atenção, vermelho = alta.
  O da GPU tem um traço embaixo, da mesma cor
- Cores por temperatura ou fixas, com os limites ajustáveis para cada componente
- Aviso do Windows quando a temperatura passa do limite escolhido
- Início junto com o Windows, direto na bandeja (opcional, em Ajustes)
- Atualização pelo próprio app, com um clique
- Uso e clock por núcleo; uso, VRAM, energia, fan e clock da GPU

## O que é suportado

| | Como lê | Precisa de |
|---|---|---|
| CPU Ryzen | driver PawnIO, módulo `AMDFamily17` | driver (incluído no app) e administrador |
| CPU Intel | driver PawnIO, módulo `IntelMSR` | driver (incluído no app) e administrador |
| GPU NVIDIA | NVML (`nvml.dll`) | driver da NVIDIA |
| Uso e clock dos núcleos | contadores do Windows | nada |

Testado em Ryzen 5 3600 e RTX 3060 Ti. A leitura de CPUs Intel segue a
documentação da Intel, mas ainda não foi testada em uma. GPUs AMD não são lidas.

Os Ryzen informam uma temperatura do processador e uma por chiplet, não uma
por núcleo.

## Driver da CPU

Só um driver de kernel lê a temperatura da CPU. O app traz o instalador oficial
do [PawnIO](https://pawnio.eu) 2.2.0, que é assinado e funciona com a
Integridade de Memória do Windows ligada. O instalador do Axios Temp já o
instala, sem baixar nada (dá para desmarcar). Se ele faltar, clique em
**Instalar driver**: o app pede administrador, instala e reabre lendo a CPU.

Depois disso, ele pede administrador ao abrir. Recusando, abre assim mesmo, sem
a temperatura da CPU. Para remover o driver, desinstale "PawnIO" em
Configurações > Aplicativos.

## Atualizações

O app consulta a última release do GitHub ao abrir e a cada 6 horas (dá para
desligar em Ajustes). Havendo versão nova, ele avisa na bandeja e mostra o botão
**Atualizar** no rodapé: baixa, confere a assinatura, instala e reabre.

Para publicar uma versão:

1. Aumente `version` no `Cargo.toml` e rode `cargo build` (atualiza o `Cargo.lock`)
2. Faça commit e push na `main`
3. `node scripts/release.mjs notas.md`, com as novidades em `notas.md`

O script usa a chave privada em `~/.tauri/axios-temp-updater.key`. **Faça backup
dela e nunca a publique**: sem ela, quem já instalou não recebe mais atualizações.

O repositório precisa ser público, senão o app não consegue baixar. Versões
anteriores à 0.2.0 não têm atualizador e precisam ser trocadas à mão uma vez.

## Desenvolvimento

    cargo test
    cargo build --release            # target\release\axios-temp.exe
    node scripts/release.mjs --build-only   # dist\ (instalador), sem publicar
    axios-temp --demo                # interface com valores inventados
    axios-temp --probe saida.txt     # leituras dos sensores em texto

**Iniciar junto com o Windows** cria a tarefa "Axios Temp" no Agendador de
Tarefas, que abre o app com `--hidden`. Ela só abre como administrador (sem o
UAC a cada login) se o `.exe` estiver em Arquivos de Programas. Desinstalar o
app remove a tarefa.

As configurações ficam em `%APPDATA%\Axios Temp\config.json`.

## Licenças de terceiros

`assets/pawnio/AMDFamily17.bin` e `IntelMSR.bin` vêm do PawnIO.Modules 0.2.12, de namazso, sob
LGPL-2.1 (texto em `assets/pawnio/COPYING`). Código-fonte:
https://github.com/namazso/PawnIO.Modules

`assets/pawnio/PawnIO_setup.exe` é o instalador oficial 2.2.0, sem modificação
(SHA-256 `1f519a22e47187f70a1379a48ca604981c4fcf694f4e65b734aaa74a9fba3032`).
O PawnIO é gratuito, mas proprietário: confirme com o autor antes de distribuir
o Axios Temp publicamente com ele embutido.
