//! The one error type, and the refusals an operation declares.

use std::any::Any;
use std::fmt;

use serde::de::DeserializeOwned;
use serde_json::Value;

use super::response::Response;

/// Why a transport could not complete a request.
pub type TransportError = Box<dyn std::error::Error + Send + Sync + 'static>;

/// What a method returns when it does not return its value.
///
/// A response outside 200 to 299 is always an error: [`Error::Refusal`] when the operation declares a refusal the
/// response matches, [`Error::Api`] otherwise.
#[non_exhaustive]
pub enum Error {
    /// The client or the call was set up wrongly. Nothing was sent.
    Config(String),
    /// The request did not complete. Holds the cause.
    Transport(TransportError),
    /// The API answered outside 200 to 299 and no declared refusal matched.
    Api(Response),
    /// The API answered with a refusal the operation declares.
    Refusal(Refused),
    /// The API answered inside 200 to 299 with a body that is not the method's return type.
    Decode {
        /// The response that could not be read.
        response: Response,
        /// What was wrong with it.
        message: String,
    },
}

impl Error {
    /// A configuration error with this message.
    pub fn config(message: impl Into<String>) -> Self {
        Self::Config(message.into())
    }

    /// The declared refusal this error holds, when it holds one of type `T`.
    pub fn refusal<T: Any>(&self) -> Option<&T> {
        match self {
            Self::Refusal(refused) => refused.get(),
            _ => None,
        }
    }

    /// The response this error came from. A configuration or a transport error has none.
    pub fn response(&self) -> Option<&Response> {
        match self {
            Self::Api(response) | Self::Decode { response, .. } => Some(response),
            Self::Refusal(refused) => Some(&refused.response),
            Self::Config(_) | Self::Transport(_) => None,
        }
    }

    /// The status of the response this error came from.
    pub fn status(&self) -> Option<u16> {
        self.response().map(|response| response.status)
    }
}

impl fmt::Debug for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Config(message) => f.debug_tuple("Config").field(message).finish(),
            Self::Transport(cause) => f.debug_tuple("Transport").field(cause).finish(),
            Self::Api(response) => f.debug_tuple("Api").field(response).finish(),
            Self::Refusal(refused) => f.debug_tuple("Refusal").field(refused).finish(),
            Self::Decode { response, message } => f
                .debug_struct("Decode")
                .field("message", message)
                .field("response", response)
                .finish(),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Config(message) => write!(f, "the client is set up wrongly: {message}"),
            Self::Transport(cause) => write!(f, "the request did not complete: {cause}"),
            Self::Api(response) => write!(f, "the API answered {}", response.status),
            Self::Refusal(refused) => write!(f, "the request was refused ({})", refused.status),
            Self::Decode { message, .. } => write!(f, "the response could not be read: {message}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Transport(cause) => Some(cause.as_ref()),
            _ => None,
        }
    }
}

/// A declared refusal the API answered with: its status, the response, and the decoded component.
pub struct Refused {
    /// The response's status.
    pub status: u16,
    /// The response as it arrived.
    pub response: Response,
    component: Box<dyn Any + Send + Sync>,
}

impl Refused {
    /// The decoded component, when it is a `T`.
    pub fn get<T: Any>(&self) -> Option<&T> {
        self.component.downcast_ref()
    }
}

impl fmt::Debug for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Refused")
            .field("status", &self.status)
            .field("response", &self.response)
            .finish_non_exhaustive()
    }
}

/// A refusal an operation declares: a response with this status whose body is a JSON object holding every required
/// member decodes to `T`.
#[derive(Clone)]
pub struct Refusal {
    status: u16,
    required: Vec<&'static str>,
    type_name: &'static str,
    decode: fn(&Value) -> Option<Box<dyn Any + Send + Sync>>,
}

impl Refusal {
    /// Declares that a response with `status` holding every `required` member is a `T`.
    pub fn of<T>(status: u16, required: &'static [&'static str]) -> Self
    where
        T: DeserializeOwned + Send + Sync + 'static,
    {
        Self {
            status,
            required: required.to_vec(),
            type_name: std::any::type_name::<T>(),
            decode: decode_as::<T>,
        }
    }

    /// The status this refusal answers with.
    pub fn status(&self) -> u16 {
        self.status
    }

    /// Adds a member a body must hold to be this refusal.
    pub fn requires(&mut self, member: &'static str) -> &mut Self {
        self.required.push(member);
        self
    }

    /// The members a body must hold to be this refusal.
    pub fn required(&self) -> &[&'static str] {
        &self.required
    }
}

impl fmt::Debug for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Refusal")
            .field("status", &self.status)
            .field("required", &self.required)
            .field("type", &self.type_name)
            .finish()
    }
}

fn decode_as<T>(body: &Value) -> Option<Box<dyn Any + Send + Sync>>
where
    T: DeserializeOwned + Send + Sync + 'static,
{
    let component = T::deserialize(body).ok()?;

    Some(Box::new(component))
}

/// The error for a response outside 200 to 299: the first declared refusal it matches, or an API error.
///
/// A refusal matches when the status is its own, the body is a JSON object holding every member it requires, and the
/// body decodes to its type. A body that fails any of the three is an API error, as it is in the PHP client.
pub(crate) fn failure(refusals: &[Refusal], response: Response) -> Error {
    let status = response.status;
    let mut declared = refusals
        .iter()
        .filter(|refusal| refusal.status == status)
        .peekable();

    if declared.peek().is_none() {
        return Error::Api(response);
    }

    let Ok(body @ Value::Object(_)) = serde_json::from_slice::<Value>(&response.body) else {
        return Error::Api(response);
    };

    for refusal in declared {
        if !refusal
            .required
            .iter()
            .all(|member| body.get(member).is_some())
        {
            continue;
        }

        if let Some(component) = (refusal.decode)(&body) {
            return Error::Refusal(Refused {
                status,
                response,
                component,
            });
        }
    }

    Error::Api(response)
}
