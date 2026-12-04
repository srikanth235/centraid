INSERT INTO catalog_history(vault,sequence,hash) VALUES(?1,?2,?3) ON CONFLICT(vault,sequence) DO UPDATE SET hash=excluded.hash
