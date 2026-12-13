//! Accounts, IMAP/POP3/SMTP, and MIME for Corvid.
//!
//! Standards: RFC 3501/9051 (IMAP), RFC 5321 (SMTP), RFC 1939 (POP3), RFC 5322 and
//! RFC 2045-2049 (MIME). Every deviation belongs in `docs/DEVIATIONS.md` with a test.
//!
//! The crate implements MIME parsing and charset decoding, message generation (text, HTML, and
//! base64 attachments), IMAP sync primitives, and SMTP send. Add dependencies phase by phase so
//! the supply-chain review stays small.

pub mod charset;
pub mod compose;
pub mod imap;
pub mod mime;
pub mod oauth2;
pub mod smtp;
pub mod tls;

pub use compose::{ComposeError, OutgoingAttachment, OutgoingMessage, build, content_type_for};
pub use imap::{FetchedMessage, FolderListing, IdleEvent, ImapClient, ImapError, SelectInfo};
pub use mime::{Address, Attachment, MimeError, ParsedMessage, parse};
pub use oauth2::{
    AuthorizeRequest, CodeExchangeRequest, OAuth2Error, Pkce, RefreshRequest, RevokeRequest,
    TokenSet, authorization_url, exchange_code, parse_authorization_response, random_state,
    refresh_access_token, revoke_token,
};
pub use smtp::{SmtpClient, SmtpError};
pub use tls::Security;
