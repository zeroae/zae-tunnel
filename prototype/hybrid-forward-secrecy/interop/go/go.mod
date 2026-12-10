module prototype/peer

go 1.24

require (
	github.com/flynn/noise v0.0.0
	golang.org/x/crypto v0.31.0 // indirect
	golang.org/x/sys v0.28.0 // indirect
)

// A fork's branch, fetched by interop.sh at a pinned commit.
replace github.com/flynn/noise => ../../target/interop/flynn-ikhfs
