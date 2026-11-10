use db::{CancelToken, Client, ConnectParams, ExecuteOptions};
use session::dump::{dump_statements, next_batch};

const URL: &str = "CRYO_TEST_RESTORE_URL";
const FILE: &str = "CRYO_TEST_RESTORE_FILE";

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a live server and a dump file"]
async fn restores_a_dump_on_one_session() {
    let (Ok(url), Ok(file)) = (std::env::var(URL), std::env::var(FILE)) else {
        eprintln!("skipping: set {URL} and {FILE}");
        return;
    };
    let params = ConnectParams::from_url(&url).expect("valid test url");
    let driver = params.driver;
    let text = std::fs::read_to_string(file).expect("dump file");
    let script = dump_statements(driver, &text);
    assert!(!script.statements.is_empty());
    let client = Client::connect(params).await.expect("connect");
    let session = client.session().await.expect("session");
    let mut done = 0;
    let mut singles = 0;
    while let Some(batch) = next_batch(&script.statements[done..], 50) {
        let options = ExecuteOptions::default().with_row_limit(Some(1));
        let options = if batch.single {
            singles += 1;
            options.single_statement()
        } else {
            options
        };
        let outcomes = session
            .execute(&batch.sql, options, CancelToken::new())
            .await
            .expect("execute");
        for outcome in &outcomes {
            assert!(outcome.is_ok(), "{}\n{outcome:#?}", batch.sql);
        }
        done += batch.count;
    }
    eprintln!(
        "{done} statements, {singles} sent whole, skipped: {:?}",
        script.skipped
    );
}
