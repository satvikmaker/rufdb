# Everything that bench/run.js needs, always the same. From the repository:
#
#   docker build -f bench/Dockerfile -t rufdb-bench .
#   docker run --rm --network none --volume "$PWD/results:/results" rufdb-bench
FROM node:24-trixie-slim@sha256:fc3d17e5f2086c620cceb5410af6a7b1e44e6e3079865fbd991101784c896fe6 AS node

FROM rust:1-slim-trixie@sha256:bdf548b9314415469f081d13981d641e7720fb716ca288af2006993cdf8fd819 AS build
COPY --from=node /usr/local/bin/node /usr/local/bin/
COPY --from=node /usr/local/lib/node_modules /usr/local/lib/node_modules
RUN ln -s ../lib/node_modules/npm/bin/npm-cli.js /usr/local/bin/npm
WORKDIR /rufdb
COPY Cargo.toml Cargo.lock README.md LICENSE ./
COPY src src
COPY tests tests
COPY examples examples
COPY bindings/node bindings/node
RUN cd bindings/node && npm ci && npm run build && rm -rf node_modules target
COPY bench bench
RUN cd bench && npm ci

FROM node
COPY --from=build /rufdb/bindings/node /rufdb/bindings/node
COPY --from=build /rufdb/bench /rufdb/bench
WORKDIR /rufdb/bench
# On a volume, which is an ordinary directory of the machine: a container's own
# files go through one more layer.
VOLUME /data /results
ENV DIRECTORY=/data
CMD ["node", "run.js", "/results/comparison.json"]
