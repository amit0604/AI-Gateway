Put the organization root CA here (*.crt or *.pem) before building the image to trust
Keycloak, LDAPS or AI servers that use the organization's certificates.
Alternatively mount a CA bundle at runtime and set SSL_CERT_FILE (see the stack file).
