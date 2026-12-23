//! The translation between the words of the port and those of `proto-snmp`
//! (ARC-protocol-crates-beside-the-core §15). Each word maps one to one, both ways, so that a
//! target receives what it received before the crate existed.

use std::sync::Arc;

use imedge_app::snmp::{
    AuthProtocol, Oid, PrivProtocol, Secret, Security, SnmpCredential, SnmpError, SnmpOperation,
    SnmpResult, SnmpTarget, SnmpValue, VarBind,
};

pub fn operation(operation: &SnmpOperation) -> proto_snmp::Operation {
    let list = |oids: &[Oid]| oids.iter().map(oid).collect();
    match operation {
        SnmpOperation::Get(oids) => proto_snmp::Operation::Get(list(oids)),
        SnmpOperation::GetNext(oids) => proto_snmp::Operation::GetNext(list(oids)),
        SnmpOperation::GetBulk {
            non_repeaters,
            max_repetitions,
            oids,
        } => proto_snmp::Operation::GetBulk {
            non_repeaters: *non_repeaters,
            max_repetitions: *max_repetitions,
            oids: list(oids),
        },
        SnmpOperation::Walk(root) => proto_snmp::Operation::Walk(oid(root)),
    }
}

pub fn target(target: &SnmpTarget) -> proto_snmp::Target {
    proto_snmp::Target {
        address: target.address,
        credential: Arc::new(credential(&target.credential)),
        timeout: target.timeout,
    }
}

fn oid(oid: &Oid) -> proto_snmp::Oid {
    proto_snmp::Oid::new(oid.arcs().to_vec())
}

pub fn oid_of(oid: &proto_snmp::Oid) -> Oid {
    Oid::new(oid.arcs().to_vec())
}

pub fn secret(secret: &Secret) -> proto_snmp::Secret {
    proto_snmp::Secret::new(secret.expose())
}

fn credential(credential: &SnmpCredential) -> proto_snmp::Credential {
    match credential {
        SnmpCredential::V1 { community } => proto_snmp::Credential::V1 {
            community: secret(community),
        },
        SnmpCredential::V2c { community } => proto_snmp::Credential::V2c {
            community: secret(community),
        },
        SnmpCredential::V3 {
            user,
            context,
            security: s,
        } => proto_snmp::Credential::V3 {
            user: user.clone(),
            context: context.clone(),
            security: security(s),
        },
    }
}

pub fn security(security: &Security) -> proto_snmp::Security {
    match security {
        Security::NoAuthNoPriv => proto_snmp::Security::NoAuthNoPriv,
        Security::AuthNoPriv {
            auth: a,
            auth_password,
        } => proto_snmp::Security::AuthNoPriv {
            auth: auth(*a),
            auth_password: secret(auth_password),
        },
        Security::AuthPriv {
            auth: a,
            auth_password,
            privacy: p,
            priv_password,
        } => proto_snmp::Security::AuthPriv {
            auth: auth(*a),
            auth_password: secret(auth_password),
            privacy: privacy(*p),
            priv_password: secret(priv_password),
        },
    }
}

pub fn auth(protocol: AuthProtocol) -> proto_snmp::AuthProtocol {
    match protocol {
        AuthProtocol::Md5 => proto_snmp::AuthProtocol::Md5,
        AuthProtocol::Sha1 => proto_snmp::AuthProtocol::Sha1,
        AuthProtocol::Sha224 => proto_snmp::AuthProtocol::Sha224,
        AuthProtocol::Sha256 => proto_snmp::AuthProtocol::Sha256,
        AuthProtocol::Sha384 => proto_snmp::AuthProtocol::Sha384,
        AuthProtocol::Sha512 => proto_snmp::AuthProtocol::Sha512,
    }
}

pub fn privacy(protocol: PrivProtocol) -> proto_snmp::PrivProtocol {
    match protocol {
        PrivProtocol::Des => proto_snmp::PrivProtocol::Des,
        PrivProtocol::TripleDes => proto_snmp::PrivProtocol::TripleDes,
        PrivProtocol::Aes128 => proto_snmp::PrivProtocol::Aes128,
        PrivProtocol::Aes192 => proto_snmp::PrivProtocol::Aes192,
        PrivProtocol::Aes256 => proto_snmp::PrivProtocol::Aes256,
        PrivProtocol::Aes192C => proto_snmp::PrivProtocol::Aes192C,
        PrivProtocol::Aes256C => proto_snmp::PrivProtocol::Aes256C,
    }
}

pub fn answer(answer: proto_snmp::Answer) -> SnmpResult {
    answer
        .map(|varbinds| varbinds.into_iter().map(varbind).collect())
        .map_err(error)
}

pub fn varbind(varbind: proto_snmp::VarBind) -> VarBind {
    VarBind {
        oid: oid_of(&varbind.oid),
        value: value(varbind.value),
    }
}

pub fn value(value: proto_snmp::Value) -> SnmpValue {
    use proto_snmp::Value;
    match value {
        Value::Integer(i) => SnmpValue::Integer(i),
        Value::OctetString(b) => SnmpValue::OctetString(b),
        Value::Null => SnmpValue::Null,
        Value::ObjectIdentifier(o) => SnmpValue::ObjectIdentifier(oid_of(&o)),
        Value::IpAddress(a) => SnmpValue::IpAddress(a),
        Value::Counter32(n) => SnmpValue::Counter32(n),
        Value::Gauge32(n) => SnmpValue::Gauge32(n),
        Value::TimeTicks(n) => SnmpValue::TimeTicks(n),
        Value::Opaque(b) => SnmpValue::Opaque(b),
        Value::Counter64(n) => SnmpValue::Counter64(n),
        Value::NoSuchObject => SnmpValue::NoSuchObject,
        Value::NoSuchInstance => SnmpValue::NoSuchInstance,
        Value::EndOfMibView => SnmpValue::EndOfMibView,
        Value::Other { tag, data } => SnmpValue::Other { tag, data },
    }
}

fn error(error: proto_snmp::Error) -> SnmpError {
    use proto_snmp::Error;
    match error {
        Error::Timeout { target } => SnmpError::Timeout { target },
        Error::Credential { target, reason } => SnmpError::Credential { target, reason },
        Error::Agent {
            target,
            status,
            code,
            index,
        } => SnmpError::Agent {
            target,
            status,
            code,
            index,
        },
        Error::NotInVersion { target, operation } => SnmpError::NotInVersion { target, operation },
        Error::Stopped { target } => SnmpError::Stopped { target },
        Error::Failed { target, message } => SnmpError::Failed { target, message },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // The adapter's half of `values_keep_their_type`, whose crate half `proto-snmp` holds.
    #[test]
    fn values_keep_their_type() {
        use proto_snmp::Value;
        let cases = [
            (Value::Integer(-3), SnmpValue::Integer(-3)),
            (Value::Gauge32(9), SnmpValue::Gauge32(9)),
            (Value::Counter64(1 << 40), SnmpValue::Counter64(1 << 40)),
            (
                Value::OctetString(b"eth0".to_vec()),
                SnmpValue::OctetString(b"eth0".to_vec()),
            ),
            (Value::EndOfMibView, SnmpValue::EndOfMibView),
        ];
        for (from, to) in cases {
            assert_eq!(value(from), to);
        }
    }
}
