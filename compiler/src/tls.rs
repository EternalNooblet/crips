//! Minimal TLS registry client/server bindings over the system OpenSSL library.
//!
//! The compiler and built-in registry remain dependency-free at the Rust crate
//! level; these bindings link the platform OpenSSL (`libssl`/`libcrypto`).

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::io::{self, Read, Write};
use std::net::{IpAddr, TcpStream};
use std::os::fd::AsRawFd;
use std::ptr;
use std::time::Duration;

#[repr(C)]
struct SslCtx {
    _private: [u8; 0],
}
#[repr(C)]
struct Ssl {
    _private: [u8; 0],
}
#[repr(C)]
struct SslMethod {
    _private: [u8; 0],
}
#[repr(C)]
struct X509VerifyParam {
    _private: [u8; 0],
}

type SslMethodPtr = *const SslMethod;

#[link(name = "ssl")]
extern "C" {
    fn TLS_client_method() -> SslMethodPtr;
    fn TLS_server_method() -> SslMethodPtr;
    fn SSL_CTX_new(method: SslMethodPtr) -> *mut SslCtx;
    fn SSL_CTX_free(ctx: *mut SslCtx);
    fn SSL_CTX_set_default_verify_paths(ctx: *mut SslCtx) -> c_int;
    fn SSL_CTX_load_verify_locations(
        ctx: *mut SslCtx,
        file: *const c_char,
        path: *const c_char,
    ) -> c_int;
    fn SSL_CTX_set_verify(ctx: *mut SslCtx, mode: c_int, cb: *const c_void);
    fn SSL_CTX_use_certificate_chain_file(ctx: *mut SslCtx, file: *const c_char) -> c_int;
    fn SSL_CTX_use_PrivateKey_file(
        ctx: *mut SslCtx,
        file: *const c_char,
        file_type: c_int,
    ) -> c_int;
    fn SSL_CTX_check_private_key(ctx: *const SslCtx) -> c_int;
    fn SSL_new(ctx: *mut SslCtx) -> *mut Ssl;
    fn SSL_free(ssl: *mut Ssl);
    fn SSL_set_fd(ssl: *mut Ssl, fd: c_int) -> c_int;
    fn SSL_connect(ssl: *mut Ssl) -> c_int;
    fn SSL_accept(ssl: *mut Ssl) -> c_int;
    fn SSL_read(ssl: *mut Ssl, buf: *mut c_void, num: c_int) -> c_int;
    fn SSL_write(ssl: *mut Ssl, buf: *const c_void, num: c_int) -> c_int;
    fn SSL_shutdown(ssl: *mut Ssl) -> c_int;
    fn SSL_ctrl(ssl: *mut Ssl, cmd: c_int, larg: i64, parg: *mut c_void) -> i64;
    fn SSL_set1_host(ssl: *mut Ssl, hostname: *const c_char) -> c_int;
    fn SSL_get0_param(ssl: *mut Ssl) -> *mut X509VerifyParam;
    fn SSL_get_error(ssl: *const Ssl, ret: c_int) -> c_int;
}

#[link(name = "crypto")]
extern "C" {
    fn X509_VERIFY_PARAM_set1_ip_asc(param: *mut X509VerifyParam, ipasc: *const c_char) -> c_int;
    fn ERR_get_error() -> u64;
    fn ERR_error_string_n(code: u64, buf: *mut c_char, len: usize);
}

const SSL_VERIFY_PEER: c_int = 1;
const SSL_FILETYPE_PEM: c_int = 1;
const SSL_CTRL_SET_TLSEXT_HOSTNAME: c_int = 55;
const TLSEXT_NAMETYPE_HOST_NAME: i64 = 0;

const SSL_ERROR_WANT_READ: c_int = 2;
const SSL_ERROR_WANT_WRITE: c_int = 3;
const SSL_ERROR_SYSCALL: c_int = 5;
const SSL_ERROR_ZERO_RETURN: c_int = 6;

fn openssl_error(prefix: &str) -> String {
    unsafe {
        let code = ERR_get_error();
        if code == 0 {
            return format!("{}: OpenSSL error", prefix);
        }
        let mut buf = [0 as c_char; 256];
        ERR_error_string_n(code, buf.as_mut_ptr(), buf.len());
        let msg = CStr::from_ptr(buf.as_ptr()).to_string_lossy().to_string();
        format!("{}: {}", prefix, msg)
    }
}

fn cstring(s: &str, what: &str) -> Result<CString, String> {
    CString::new(s).map_err(|_| format!("{} contains an interior NUL byte", what))
}

pub struct TlsStream {
    tcp: TcpStream,
    ssl: *mut Ssl,
    ctx: *mut SslCtx,
    own_ctx: bool,
}

impl Drop for TlsStream {
    fn drop(&mut self) {
        unsafe {
            if !self.ssl.is_null() {
                let _ = SSL_shutdown(self.ssl);
                SSL_free(self.ssl);
            }
            if self.own_ctx && !self.ctx.is_null() {
                SSL_CTX_free(self.ctx);
            }
        }
    }
}

impl TlsStream {
    pub fn connect(host: &str, _port: u16, addr: &str) -> Result<TlsStream, String> {
        let tcp = TcpStream::connect(addr).map_err(|e| format!("cannot connect to {}: {}", addr, e))?;
        let _ = tcp.set_read_timeout(Some(Duration::from_secs(20)));
        let _ = tcp.set_write_timeout(Some(Duration::from_secs(20)));
        let host_c = cstring(host, "TLS host")?;
        unsafe {
            let ctx = SSL_CTX_new(TLS_client_method());
            if ctx.is_null() {
                return Err(openssl_error("SSL_CTX_new"));
            }
            let _ = SSL_CTX_set_default_verify_paths(ctx);
            if let Ok(cafile) = std::env::var("CRIPS_CAFILE") {
                if !cafile.is_empty() {
                    let ca_c = cstring(&cafile, "CRIPS_CAFILE")?;
                    if SSL_CTX_load_verify_locations(ctx, ca_c.as_ptr(), ptr::null()) != 1 {
                        let err = openssl_error("cannot load CRIPS_CAFILE");
                        SSL_CTX_free(ctx);
                        return Err(err);
                    }
                }
            }
            SSL_CTX_set_verify(ctx, SSL_VERIFY_PEER, ptr::null());

            let ssl = SSL_new(ctx);
            if ssl.is_null() {
                let err = openssl_error("SSL_new");
                SSL_CTX_free(ctx);
                return Err(err);
            }
            let sni_ok = SSL_ctrl(
                ssl,
                SSL_CTRL_SET_TLSEXT_HOSTNAME,
                TLSEXT_NAMETYPE_HOST_NAME,
                host_c.as_ptr() as *mut c_void,
            ) == 1;
            let host_ok = if host.parse::<IpAddr>().is_ok() {
                let param = SSL_get0_param(ssl);
                !param.is_null() && X509_VERIFY_PARAM_set1_ip_asc(param, host_c.as_ptr()) == 1
            } else {
                SSL_set1_host(ssl, host_c.as_ptr()) == 1
            };
            if !sni_ok || !host_ok || SSL_set_fd(ssl, tcp.as_raw_fd()) != 1 || SSL_connect(ssl) != 1 {
                let err = openssl_error("TLS handshake failed");
                SSL_free(ssl);
                SSL_CTX_free(ctx);
                return Err(err);
            }
            Ok(TlsStream {
                tcp,
                ssl,
                ctx,
                own_ctx: true,
            })
        }
    }

    fn read_ssl(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            let want = buf.len().min(c_int::MAX as usize) as c_int;
            let ret = unsafe { SSL_read(self.ssl, buf.as_mut_ptr() as *mut c_void, want) };
            if ret > 0 {
                return Ok(ret as usize);
            }
            let err = unsafe { SSL_get_error(self.ssl, ret) };
            match err {
                SSL_ERROR_ZERO_RETURN => return Ok(0),
                SSL_ERROR_WANT_READ | SSL_ERROR_WANT_WRITE => continue,
                SSL_ERROR_SYSCALL if ret == 0 => return Ok(0),
                _ => {
                    return Err(io::Error::new(
                        io::ErrorKind::Other,
                        format!("TLS read failed (SSL error {})", err),
                    ))
                }
            }
        }
    }

    fn write_ssl(&mut self, buf: &[u8]) -> io::Result<usize> {
        loop {
            let want = buf.len().min(c_int::MAX as usize) as c_int;
            let ret = unsafe { SSL_write(self.ssl, buf.as_ptr() as *const c_void, want) };
            if ret > 0 {
                return Ok(ret as usize);
            }
            let err = unsafe { SSL_get_error(self.ssl, ret) };
            match err {
                SSL_ERROR_WANT_READ | SSL_ERROR_WANT_WRITE => continue,
                _ => {
                    return Err(io::Error::new(
                        io::ErrorKind::Other,
                        format!("TLS write failed (SSL error {})", err),
                    ))
                }
            }
        }
    }
}

impl Read for TlsStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let _ = &self.tcp;
        self.read_ssl(buf)
    }
}

impl Write for TlsStream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let _ = &self.tcp;
        self.write_ssl(buf)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub struct TlsAcceptor {
    ctx: *mut SslCtx,
}

impl Drop for TlsAcceptor {
    fn drop(&mut self) {
        if !self.ctx.is_null() {
            unsafe { SSL_CTX_free(self.ctx) };
            self.ctx = ptr::null_mut();
        }
    }
}

impl TlsAcceptor {
    pub fn new(cert_path: &str, key_path: &str) -> Result<TlsAcceptor, String> {
        let cert_c = cstring(cert_path, "TLS certificate path")?;
        let key_c = cstring(key_path, "TLS key path")?;
        unsafe {
            let ctx = SSL_CTX_new(TLS_server_method());
            if ctx.is_null() {
                return Err(openssl_error("SSL_CTX_new"));
            }
            if SSL_CTX_use_certificate_chain_file(ctx, cert_c.as_ptr()) != 1 {
                let err = openssl_error("cannot load TLS certificate");
                SSL_CTX_free(ctx);
                return Err(err);
            }
            if SSL_CTX_use_PrivateKey_file(ctx, key_c.as_ptr(), SSL_FILETYPE_PEM) != 1 {
                let err = openssl_error("cannot load TLS private key");
                SSL_CTX_free(ctx);
                return Err(err);
            }
            if SSL_CTX_check_private_key(ctx) != 1 {
                let err = openssl_error("TLS private key does not match certificate");
                SSL_CTX_free(ctx);
                return Err(err);
            }
            Ok(TlsAcceptor { ctx })
        }
    }

    pub fn accept(&self, tcp: TcpStream) -> Result<TlsStream, String> {
        let _ = tcp.set_read_timeout(Some(Duration::from_secs(20)));
        let _ = tcp.set_write_timeout(Some(Duration::from_secs(20)));
        unsafe {
            let ssl = SSL_new(self.ctx);
            if ssl.is_null() {
                return Err(openssl_error("SSL_new"));
            }
            if SSL_set_fd(ssl, tcp.as_raw_fd()) != 1 || SSL_accept(ssl) != 1 {
                let err = openssl_error("TLS accept failed");
                SSL_free(ssl);
                return Err(err);
            }
            Ok(TlsStream {
                tcp,
                ssl,
                ctx: self.ctx,
                own_ctx: false,
            })
        }
    }
}
