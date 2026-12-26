# vetis-wsgi

[![Crates.io downloads](https://img.shields.io/crates/d/vetis-wsgi)](https://crates.io/crates/vetis-wsgi) [![crates.io](https://img.shields.io/crates/v/vetis-wsgi?style=flat-square)](https://crates.io/crates/vetis-wsgi) [![Build Status](https://github.com/vetis-server/vetis-wsgi/actions/workflows/rust.yml/badge.svg?event=push)](https://github.com/vetis-server/vetis-wsgi/actions/workflows/rust.yml) ![Crates.io MSRV](https://img.shields.io/crates/msrv/vetis-wsgi) [![Documentation](https://docs.rs/vetis-wsgi/badge.svg)](https://docs.rs/vetis-wsgi/latest/vetis-wsgi) [![MIT licensed](https://img.shields.io/badge/license-MIT-blue.svg)](https://github.com/vetis-server/vetis-wsgi/blob/main/LICENSE.md)  [![codecov](https://codecov.io/gh/vetis-server/vetis-wsgi/graph/badge.svg?token=T0HSBAPVSI)](https://codecov.io/gh/vetis-server/vetis-wsgi)

vetis-wsgi adds WSGI support to your vetis server!

## Installation

Add this to your `Cargo.toml`:

```toml
[dependencies]
vetis-wsgi = "0.1.0"
```

## Using API

```rust,ignore
WsgiHook::builder()
  .matcher(PathMatcher::new(
      PathMatcherConfig::builder()
          .add_path("/*")
          .build()?,
  ))
  .directory(".")
  .application("main:app")
  .build()?;
```

## vetis.yaml

```yaml
name: "wsgi"
matcher:
  type: "path"
  paths:
    - "/*"
directory: "."
application: "main:app"
```

### Configuration Options

- **matcher**: If set, this hook will be only called if request meet the criteria defined by him, otherwise, all requests will call this hook (optional)
- **directory**: Path to where application sources are
- **application**: Set the application entry point with module and function, e.g. main:app

### Feature Flags

Choose the appropriate runtime feature for your project:

- `runtime-tokio` (default): Use with Tokio runtime

## License

Licensed under either of

- Apache License, Version 2.0
  (LICENSE-APACHE or <https://www.apache.org/licenses/LICENSE-2.0>)
- MIT license
  (LICENSE-MIT or <https://opensource.org/licenses/MIT>)

at your option.

## Author

Rogerio Pereira Araujo <rogerio.araujo@gmail.com>
