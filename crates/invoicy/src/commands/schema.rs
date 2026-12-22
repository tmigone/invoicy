use invoicy::schema_doc;

pub fn schema(format: &str) -> Result<(), Box<dyn std::error::Error>> {
    if format == "list" {
        print!("{}", schema_doc::formats());
        return Ok(());
    }

    let Some(doc) = schema_doc::format(format) else {
        eprintln!("Unknown format: {}", format);
        eprintln!("Run 'invoicy schema list' to see available formats");
        std::process::exit(1);
    };
    print!("{doc}");
    Ok(())
}
