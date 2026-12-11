// The Worker does nothing: the simulator serves the bucket over the S3 API itself.
export default { fetch: () => new Response(null, { status: 404 }) };
