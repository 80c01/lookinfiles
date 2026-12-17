#!/bin/sh
# Certificates, keys and requests for tools/rust_diff/diff_cert_view.c, made
# with openssl into the folder given (default build/difftest/certs)
set -e
D=${1:-build/difftest/certs}
mkdir -p "$D"
cd "$D"
openssl req -x509 -newkey rsa:2048 -nodes -keyout rsa.key -out rsa.pem -days 10 \
    -subj "/CN=example.org/O=Ex Ltd/C=FR/emailAddress=a@b.c" \
    -addext "subjectAltName=DNS:example.org,IP:192.0.2.1,IP:2001:db8::1,email:x@y,URI:https://x" \
    -addext "extendedKeyUsage=serverAuth,clientAuth,codeSigning,1.2.3.4" \
    -addext "keyUsage=digitalSignature,keyEncipherment,cRLSign,decipherOnly" 2>/dev/null
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-384 -nodes -keyout ec.key -out ec.pem -days 400 \
    -subj "/CN=ec/DC=org/DC=example" 2>/dev/null
openssl req -x509 -newkey ed25519 -nodes -keyout ed.key -out ed.pem -days 1 -subj "/CN=ed" \
    -addext "basicConstraints=critical,CA:TRUE" 2>/dev/null
openssl req -new -newkey rsa:1024 -nodes -keyout req.key -out req.csr -subj "/CN=req/OU=unit" 2>/dev/null
openssl x509 -in rsa.pem -outform DER -out rsa.der
openssl pkey -in rsa.key -pubout -out pub.pem
openssl genrsa -traditional -out trad.key 1024 2>/dev/null
openssl pkcs8 -topk8 -in ec.key -v2 aes-256-cbc -passout pass:x -out enc.key
openssl ecparam -name secp256k1 -genkey -noout -out k1.key
openssl req -x509 -key k1.key -out k1.pem -days 5000 -subj "/CN=k1/serialNumber=42/title=T" 2>/dev/null
cat rsa.pem ec.pem > chain.pem
ls
