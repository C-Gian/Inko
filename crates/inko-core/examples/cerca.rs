//! Strumento per sviluppatori: elenca i servizi di stampa e scansione in rete.
fn main() {
    println!("interfacce: {}", inko_core::mdns::local_ipv4().len());
    for s in inko_core::mdns::browse(std::time::Duration::from_secs(3)) {
        println!("{s:#?}");
    }
}
