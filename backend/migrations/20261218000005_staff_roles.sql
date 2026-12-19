-- Staff page (Cài đặt > Nhân viên). The two fixed roles of Vpage: "Giám đốc doanh nghiệp" manages staff,
-- "Nhân viên trực page" does not. Custom permission groups and per-page access will come from the ERP.
ALTER TABLE staff ADD COLUMN role TEXT NOT NULL DEFAULT 'agent' CHECK (role IN ('director', 'agent'));
