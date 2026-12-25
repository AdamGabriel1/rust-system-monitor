// rust-system-monitor - src/i18n.rs
// SPDX-License-Identifier: GPL-2.0-or-later

//! Translations, compiled into the binary.
//!
//! Source strings are English and double as lookup keys. A test makes sure
//! that every string used in the source has a translation.

use std::fmt::Display;
use std::sync::LazyLock;

type Catalog = &'static [(&'static str, &'static str)];

static CATALOG: LazyLock<Option<Catalog>> = LazyLock::new(|| {
    // The first variable that is set wins, as in setlocale(3).
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .filter_map(|name| std::env::var(name).ok())
        .find(|value| !value.is_empty())
        .and_then(|locale| catalog_for(&locale))
});

fn catalog_for(locale: &str) -> Option<Catalog> {
    locale.starts_with("pt").then_some(PORTUGUESE)
}

fn lookup(catalog: Catalog, text: &str) -> Option<&'static str> {
    catalog
        .iter()
        .find(|(key, _)| *key == text)
        .map(|(_, t)| *t)
}

/// Translate `text`, or return it unchanged.
pub fn tr(text: &'static str) -> &'static str {
    CATALOG.and_then(|c| lookup(c, text)).unwrap_or(text)
}

/// Translate `template` and fill its `{}` placeholders in order.
pub fn trf(template: &'static str, args: &[&dyn Display]) -> String {
    fill(tr(template), args)
}

fn fill(template: &str, args: &[&dyn Display]) -> String {
    let mut args = args.iter();
    let mut parts = template.split("{}");
    let mut out = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        if let Some(arg) = args.next() {
            out += &arg.to_string();
        }
        out += part;
    }
    out
}

#[rustfmt::skip]
static PORTUGUESE: Catalog = &[
    ("", ""),
    ("d", "d"),
    // Pages and window
    ("Processes", "Processos"),
    ("Resources", "Recursos"),
    ("Storage", "Armazenamento"),
    ("System", "Sistema"),
    ("Search Processes", "Pesquisar processos"),
    ("Pause Updates", "Pausar atualizações"),
    ("Main Menu", "Menu principal"),
    ("_Refresh Now", "_Atualizar agora"),
    ("_Preferences", "_Preferências"),
    ("_Keyboard Shortcuts", "Atalhos de _teclado"),
    ("_About Rust System Monitor", "_Sobre o Rust System Monitor"),
    ("A light and fast system monitor", "Um monitor de sistema leve e rápido"),
    // Shortcuts
    ("Keyboard Shortcuts", "Atalhos de teclado"),
    ("General", "Geral"),
    ("Search processes", "Pesquisar processos"),
    ("Pause updates", "Pausar atualizações"),
    ("Refresh now", "Atualizar agora"),
    ("Switch page", "Trocar de página"),
    ("Quit", "Sair"),
    ("Selected Process", "Processo selecionado"),
    ("End process", "Encerrar processo"),
    ("Force quit", "Forçar encerramento"),
    ("Copy command", "Copiar comando"),
    // Process table
    ("Name", "Nome"),
    ("User", "Usuário"),
    ("CPU", "CPU"),
    ("Memory", "Memória"),
    ("Disk Read", "Leitura"),
    ("Disk Write", "Gravação"),
    ("PID", "PID"),
    ("Threads", "Threads"),
    ("Status", "Estado"),
    ("Nice", "Nice"),
    ("CPU Time", "Tempo de CPU"),
    ("Virtual", "Virtual"),
    ("Command", "Comando"),
    ("Running", "Executando"),
    ("Sleeping", "Dormindo"),
    ("Waiting", "Aguardando"),
    ("Stopped", "Pausado"),
    ("Zombie", "Zumbi"),
    ("Idle", "Ocioso"),
    ("Unknown", "Desconhecido"),
    ("All", "Todos"),
    ("Mine", "Meus"),
    ("Active", "Ativos"),
    ("Name, command, user or PID", "Nome, comando, usuário ou PID"),
    ("No Processes Found", "Nenhum processo encontrado"),
    ("Try a different search or filter.", "Tente outra pesquisa ou filtro."),
    ("Choose which processes are listed", "Escolher quais processos são listados"),
    ("Show as Tree", "Mostrar como árvore"),
    ("{} of {} processes · {} running", "{} de {} processos · {} em execução"),
    ("Details", "Detalhes"),
    ("Pause", "Pausar"),
    ("Continue", "Continuar"),
    ("Priority", "Prioridade"),
    ("Very High", "Muito alta"),
    ("High", "Alta"),
    ("Normal", "Normal"),
    ("Low", "Baixa"),
    ("Very Low", "Muito baixa"),
    ("Copy PID", "Copiar PID"),
    ("Copy Command", "Copiar comando"),
    ("Copied to clipboard", "Copiado para a área de transferência"),
    // Process actions
    ("_Cancel", "_Cancelar"),
    ("_End Process", "_Encerrar processo"),
    ("_End", "_Encerrar"),
    ("_Force Quit", "_Forçar encerramento"),
    ("End “{}”?", "Encerrar “{}”?"),
    ("Unsaved work in this process may be lost.", "O trabalho não salvo neste processo pode ser perdido."),
    ("Force “{}” to quit?", "Forçar o encerramento de “{}”?"),
    ("The process gets no chance to save its data. Use this only if it does not respond.", "O processo não terá chance de salvar seus dados. Use apenas se ele não estiver respondendo."),
    ("Asked “{}” to end", "Encerramento de “{}” solicitado"),
    ("“{}” was forced to quit", "“{}” foi encerrado à força"),
    ("“{}” is paused", "“{}” está pausado"),
    ("“{}” continues", "“{}” voltou a executar"),
    ("Changed the priority of “{}”", "Prioridade de “{}” alterada"),
    ("“{}” is no longer running", "“{}” não está mais em execução"),
    ("Administrator rights are needed, but pkexec is not installed", "É preciso ser administrador, mas o pkexec não está instalado"),
    ("Not authorized", "Não autorizado"),
    ("The action on “{}” failed", "A ação em “{}” falhou"),
    // Process details
    ("This process has ended", "Este processo terminou"),
    ("Disk", "Disco"),
    ("Open Files", "Arquivos abertos"),
    ("Parent PID", "PID do pai"),
    ("Started", "Iniciado em"),
    ("Executable", "Executável"),
    ("Working Directory", "Diretório de trabalho"),
    ("Unit", "Unidade"),
    ("{}% · {} of CPU time", "{}% · {} de tempo de CPU"),
    ("Reading {} · Writing {}", "Lendo {} · Gravando {}"),
    ("{} resident", "{} residente"),
    ("{} without shared parts", "{} sem as partes compartilhadas"),
    ("{} in swap", "{} em swap"),
    // Resources
    ("Now", "Agora"),
    ("Per Core", "Por núcleo"),
    ("Draw one line per core", "Desenhar uma linha por núcleo"),
    ("Core {}", "Núcleo {}"),
    ("Load average {} · {} · {}", "Carga média {} · {} · {}"),
    ("Swap", "Swap"),
    ("No swap", "Sem swap"),
    ("{} cached", "{} em cache"),
    ("Network", "Rede"),
    ("Download", "Download"),
    ("Upload", "Upload"),
    ("Down {} ({} total)", "Baixando {} (total {})"),
    ("Up {} ({} total)", "Enviando {} (total {})"),
    ("Read", "Leitura"),
    ("Write", "Gravação"),
    ("Read {} ({} total)", "Leitura {} (total {})"),
    ("Write {} ({} total)", "Gravação {} (total {})"),
    ("GPU", "GPU"),
    ("Fan {}%", "Ventoinha {}%"),
    ("Temperature", "Temperatura"),
    ("Hottest sensor", "Sensor mais quente"),
    // Storage
    ("No File Systems", "Nenhum sistema de arquivos"),
    ("{} used · {} free · {} total", "{} usados · {} livres · {} no total"),
    ("also at {}", "também em {}"),
    ("Open in Files", "Abrir no gerenciador de arquivos"),
    // System
    ("Software", "Software"),
    ("Hardware", "Hardware"),
    ("Copy System Report", "Copiar relatório do sistema"),
    ("Uptime", "Tempo ligado"),
    ("Computer Name", "Nome do computador"),
    ("Operating System", "Sistema operacional"),
    ("Kernel", "Kernel"),
    ("Desktop", "Ambiente"),
    ("Model", "Modelo"),
    ("Processor", "Processador"),
    ("Graphics", "Gráficos"),
    ("{} · {} cores, {} threads", "{} · {} núcleos, {} threads"),
    ("Battery", "Bateria"),
    ("Charging", "Carregando"),
    ("Discharging", "Descarregando"),
    ("Full", "Cheia"),
    ("Not charging", "Sem carregar"),
    ("{} of original capacity", "{} da capacidade original"),
    ("{} cycles", "{} ciclos"),
    // Preferences
    ("Preferences", "Preferências"),
    ("Updates", "Atualizações"),
    ("Update Interval", "Intervalo de atualização"),
    ("Longer intervals use less power", "Intervalos maiores gastam menos energia"),
    ("{} s", "{} s"),
    ("Graph Length", "Extensão dos gráficos"),
    ("Number of measurements visible at once", "Quantidade de medições visíveis ao mesmo tempo"),
    ("Appearance", "Aparência"),
    ("Style", "Estilo"),
    ("Follow System", "Seguir o sistema"),
    ("Light", "Claro"),
    ("Dark", "Escuro"),
    ("Animations", "Animações"),
    ("Turn off to reduce motion and CPU usage", "Desative para reduzir movimento e uso de CPU"),
    ("Units", "Unidades"),
    ("Network Speed in Bits", "Velocidade da rede em bits"),
    ("Divide Process CPU Usage by Core Count", "Dividir uso de CPU dos processos pelos núcleos"),
    ("100% then means the whole processor instead of one core", "Assim, 100% significa o processador inteiro em vez de um núcleo"),
];

#[cfg(test)]
mod tests {
    use super::*;

    /// All string literals in the non-test part of a source file.
    fn literals(source: &str) -> Vec<String> {
        let source = source.split("#[cfg(test)]").next().unwrap_or_default();
        let mut found = Vec::new();
        for line in source.lines().filter(|l| !l.trim_start().starts_with("//")) {
            found.extend(line.split('"').skip(1).step_by(2).map(String::from));
        }
        found
    }

    #[test]
    fn every_catalog_entry_is_used_and_well_formed() {
        let mut used = Vec::new();
        for dir in ["src/ui", "src/backend", "src"] {
            let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(dir);
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                if path.extension().is_some_and(|e| e == "rs") && !path.ends_with("i18n.rs") {
                    used.extend(literals(&std::fs::read_to_string(path).unwrap()));
                }
            }
        }
        for (key, translation) in PORTUGUESE {
            assert!(used.iter().any(|u| u == key), "unused translation: {key:?}");
            let holes = |s: &str| s.matches("{}").count();
            assert_eq!(holes(key), holes(translation), "placeholders of {key:?}");
        }
    }

    /// Finds `tr("...")` and `trf("...")`, also across line breaks.
    #[test]
    fn every_direct_use_is_translated() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/ui");
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let source = std::fs::read_to_string(entry.path()).unwrap();
            for marker in ["tr(", "trf("] {
                for (at, _) in source.match_indices(marker) {
                    let rest = source[at + marker.len()..].trim_start();
                    let Some(text) = rest.strip_prefix('"').and_then(|r| r.split('"').next())
                    else {
                        continue;
                    };
                    if source[..at].ends_with(|c: char| c.is_alphanumeric() || c == '_') {
                        continue; // Part of a longer identifier.
                    }
                    assert!(
                        lookup(PORTUGUESE, text).is_some(),
                        "missing translation: {text:?} in {:?}",
                        entry.file_name()
                    );
                }
            }
        }
    }

    #[test]
    fn locales() {
        assert!(catalog_for("pt_BR.UTF-8").is_some());
        assert!(catalog_for("en_US.UTF-8").is_none());
        assert!(catalog_for("C").is_none());
    }

    #[test]
    fn placeholders_are_filled_in_order() {
        assert_eq!(fill("{} of {}", &[&1, &"x"]), "1 of x");
        assert_eq!(fill("{}{}", &[&1]), "1");
        // An argument containing "{}" must not be expanded again.
        assert_eq!(fill("“{}” {}", &[&"{}", &2]), "“{}” 2");
    }
}
