use super::*;

#[test]
fn cisco_sse_catalog_product_is_allowed_without_allowing_arbitrary_products() {
    assert!(validate_product("cisco-sse").is_ok());
    assert!(validate_product("cisco_sse").is_err());
    assert!(validate_product("untrusted-product").is_err());
}
